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

use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[cfg(not(feature = "no-journal"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(feature = "no-journal"))]
use std::sync::mpsc::sync_channel;
use std::sync::mpsc::{Receiver, SyncSender};
#[cfg(not(feature = "no-journal"))]
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(not(feature = "no-journal"))]
use std::thread;
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use sema_core::span::Span;
use sha2::{Digest, Sha256};

#[cfg(not(feature = "no-journal"))]
use crate::debug_snapshot::write_source_snapshot_with_provenance;
#[cfg(test)]
use crate::debug_snapshot::PatchMode;
use crate::debug_snapshot::SourceSnapshotRequest;
#[cfg(not(feature = "no-journal"))]
use crate::debug_snapshot::{
    SourceNodeLinks, SourceSnapshotPin, SOURCE_INDEX_PATH, SOURCE_SNAPSHOT_SCHEMA,
};
use crate::json;
#[cfg(not(feature = "no-journal"))]
use crate::observation::ObservationV1;
#[cfg(not(feature = "no-journal"))]
use crate::observation::MAX_OBSERVATION_BATCH_RECORDS;
use crate::observation::{ObservationPayload, ObservationRecord};
use crate::value::Value;

/// EU AI Act Art. 26(6): automatically-generated logs are retained >= 6 months.
pub const DEFAULT_RETENTION_DAYS: u32 = 186;
pub(crate) const JOURNAL_COMPILED_IN: bool = !cfg!(feature = "no-journal");
const RUN_MANIFEST_SCHEMA: &str = "sema.run-manifest/v1";
pub(crate) const RUN_COMPLETION_SCHEMA: &str = "sema.run-completion/v1";
pub(crate) const RUN_COMPLETION_PATH: &str = "completion.json";
pub(crate) const RUN_WRITER_LEASE_PATH: &str = ".writer.lock";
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
pub(crate) const MAX_RUN_COMPLETION_BYTES: u64 = 8 * 1024;
const TERMINAL_RESERVE_BYTES: u64 = 4 * 1024;
const WRITE_BUFFER_BYTES: usize = 64 * 1024;
#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
/// Start one background `fsync` while the producer still runs. The final hidden
/// completion's `F_FULLFSYNC` remains the physical durability point, but has
/// less journal data left to transfer from the host cache on the critical path.
const ASYNC_DRIVE_CACHE_CHECKPOINT_BYTES: u64 = 3 * 1024 * 1024;
/// Together with one producer-held and one worker-held command, this bounds
/// asynchronous owned-body payloads to 8 MiB. Static dense-effect variants
/// carry no body allocation.
const ASYNC_QUEUE_EVENTS: usize = 30;
// Amortize channel traffic while preserving the strict owned-body bound. A
// batch has a fixed logical-event ceiling; an observation-boundary run expands
// to allocation-free public-record pairs in the writer.
const ASYNC_BATCH_EVENTS: usize = 256;
const _: () = assert!(ASYNC_BATCH_EVENTS <= u16::MAX as usize + 1);
const _: () = assert!(ASYNC_BATCH_EVENTS <= u16::MAX as usize);
const _: () = assert!(ASYNC_BATCH_EVENTS * 2 <= u16::MAX as usize + 1);
/// Per-string retained ceiling for the structured semantic-op batch path.
/// Two fresh strings per logical event retain at most half the owned-body cap.
const SEMANTIC_BATCH_TEXT_BYTES: usize = MAX_EVENT_BODY_BYTES / (ASYNC_BATCH_EVENTS * 4);
#[cfg(not(feature = "no-journal"))]
static NEXT_RUN_NONCE: AtomicU64 = AtomicU64::new(0);

#[cfg(not(feature = "no-journal"))]
#[derive(Clone, Default)]
pub(crate) struct RunContext {
    parent_run_id: Option<String>,
    track_id: Option<String>,
    /// Observation circuit identity of the parent fan-out, when the parent
    /// declared this child's typed member node before spawning it.
    parent_circuit_id: Option<String>,
    /// The parent's typed observation node id (`obs-…`) for this child's
    /// fan-out member. Present iff `parent_circuit_id` is present.
    parent_node_id: Option<String>,
}

#[cfg(feature = "no-journal")]
#[derive(Clone, Default)]
pub(crate) struct RunContext;

#[cfg(not(feature = "no-journal"))]
impl RunContext {
    pub(crate) fn child(parent_run_id: &str, track_id: &str) -> RunContext {
        RunContext {
            parent_run_id: Some(parent_run_id.to_string()),
            track_id: Some(track_id.to_string()),
            parent_circuit_id: None,
            parent_node_id: None,
        }
    }

    /// Child context carrying the parent's typed observation identity, so the
    /// child journal can stamp every observation event with an explicit
    /// parent linkage (RT-17 cross-process correlation, identity slice).
    pub(crate) fn child_observed(
        parent_run_id: &str,
        track_id: &str,
        parent_circuit_id: &str,
        parent_node_id: &str,
    ) -> RunContext {
        RunContext {
            parent_run_id: Some(parent_run_id.to_string()),
            track_id: Some(track_id.to_string()),
            parent_circuit_id: Some(parent_circuit_id.to_string()),
            parent_node_id: Some(parent_node_id.to_string()),
        }
    }

    /// Precomputed JSON fragment appended to every observation event this run
    /// writes. Empty unless the parent supplied its full typed identity: a
    /// partial linkage is never invented.
    fn observation_link_json(&self) -> String {
        match (
            &self.parent_run_id,
            &self.parent_circuit_id,
            &self.parent_node_id,
        ) {
            (Some(run), Some(circuit), Some(node)) => format!(
                ",\"parent_run_id\":\"{}\",\"parent_circuit_id\":\"{}\",\"parent_node_id\":\"{}\"",
                json::escape(run),
                json::escape(circuit),
                json::escape(node)
            ),
            _ => String::new(),
        }
    }

    pub(crate) fn is_child(&self) -> bool {
        self.parent_run_id.is_some()
    }
}

#[cfg(feature = "no-journal")]
impl RunContext {
    pub(crate) fn child(_parent_run_id: &str, _track_id: &str) -> RunContext {
        RunContext
    }

    pub(crate) fn child_observed(
        _parent_run_id: &str,
        _track_id: &str,
        _parent_circuit_id: &str,
        _parent_node_id: &str,
    ) -> RunContext {
        RunContext
    }

    pub(crate) fn is_child(&self) -> bool {
        false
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

enum WriterBody {
    Owned(String),
    ObservePath,
    ObserveRecord,
    ModelInvokePath,
    ModelEmbedPath,
}

#[derive(Clone, Copy)]
enum BatchedWriterBody {
    Owned(u16),
    SemanticOp {
        op: u16,
        query: u16,
        round: u16,
        rejected: bool,
    },
    ObserveBoundary,
    ObservePath,
    ObserveRecord,
    ModelInvokePath,
    ModelEmbedPath,
}

impl BatchedWriterBody {
    fn as_str<'a>(self, owned: &'a [String]) -> &'a str {
        match self {
            BatchedWriterBody::Owned(index) => &owned[index as usize],
            BatchedWriterBody::SemanticOp { .. } => {
                unreachable!("semantic operation body expands before body lookup")
            }
            BatchedWriterBody::ObserveBoundary => {
                unreachable!("observation boundary expands before body lookup")
            }
            BatchedWriterBody::ObservePath => "\"kind\":\"effect\",\"path\":\"observe.record\"",
            BatchedWriterBody::ObserveRecord => "\"kind\":\"effect\",\"op\":\"observe.record\"",
            BatchedWriterBody::ModelInvokePath => "\"kind\":\"effect\",\"path\":\"model.invoke\"",
            BatchedWriterBody::ModelEmbedPath => "\"kind\":\"effect\",\"path\":\"model.embed\"",
        }
    }
}

struct WriterEvent {
    body: BatchedWriterBody,
    ts_millis: u64,
    repeats: u16,
}

struct WriterBatch {
    events: Vec<WriterEvent>,
    owned: Vec<String>,
    interned: Vec<String>,
}

impl WriterBody {
    fn as_str(&self) -> &str {
        match self {
            WriterBody::Owned(body) => body,
            WriterBody::ObservePath => "\"kind\":\"effect\",\"path\":\"observe.record\"",
            WriterBody::ObserveRecord => "\"kind\":\"effect\",\"op\":\"observe.record\"",
            WriterBody::ModelInvokePath => "\"kind\":\"effect\",\"path\":\"model.invoke\"",
            WriterBody::ModelEmbedPath => "\"kind\":\"effect\",\"path\":\"model.embed\"",
        }
    }
}

enum WriterCommand {
    Event {
        body: WriterBody,
        live: bool,
        ts_millis: u64,
    },
    Batch(WriterBatch),
    Barrier(SyncSender<Option<String>>),
    #[cfg(test)]
    Panic,
    Stop,
}

struct AsyncWriter {
    sender: SyncSender<WriterCommand>,
    /// `None` when the worker started without the writer state it was spawned for.
    handle: JoinHandle<Option<WriterState>>,
}

struct StagedCompletion {
    file: File,
    temporary: PathBuf,
    final_path: PathBuf,
    bytes: u64,
    sha256: String,
}

struct PreparedCompletion {
    file: File,
    temporary: PathBuf,
    final_path: PathBuf,
    bytes: u64,
    sha256: String,
}

#[cfg(not(feature = "no-journal"))]
enum FinalReadback {
    SyncFailed(String),
    VerificationFailed(String),
    Verified(u64),
}

#[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
struct DriveCacheCheckpointTestHook {
    threshold_bytes: u64,
    started: SyncSender<()>,
    release: Mutex<Receiver<()>>,
    joining: SyncSender<()>,
    completion_syncing: SyncSender<()>,
    fail: bool,
}

#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
struct DriveCacheCheckpoint {
    handle: Option<JoinHandle<std::io::Result<()>>>,
    #[cfg(test)]
    hook: Option<Arc<DriveCacheCheckpointTestHook>>,
}

#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
impl DriveCacheCheckpoint {
    fn join(mut self) {
        self.join_inner();
    }

    fn join_inner(&mut self) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        #[cfg(test)]
        if let Some(hook) = self.hook.as_ref() {
            let _ = hook.joining.send(());
        }
        let _ = handle.join();
    }
}

#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
impl Drop for DriveCacheCheckpoint {
    fn drop(&mut self) {
        self.join_inner();
    }
}

#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
fn join_drive_cache_checkpoint_slot(slot: &Mutex<Option<DriveCacheCheckpoint>>) {
    let checkpoint = slot
        .lock()
        .expect("drive-cache checkpoint lock poisoned")
        .take();
    if let Some(checkpoint) = checkpoint {
        checkpoint.join();
    }
}

struct WriterState {
    file: Option<File>,
    path: PathBuf,
    seq: u64,
    prev_hash: [u8; 32],
    prev_hash_hex: [u8; 64],
    write_error: Option<String>,
    sink_failed: bool,
    bytes_written: u64,
    max_bytes: u64,
    quota_exceeded: bool,
    line_scratch: String,
    cached_ts_millis: Option<u64>,
    /// `journal.gap(event_too_large)` records durably appended during this
    /// state's tenure; drained into `Journal::pending_gap_observations` when
    /// the state is restored to its owner.
    recorded_event_gaps: u64,
    cached_ts_ascii: String,
    hash_scratch: Vec<u8>,
    content_digest: ring::digest::Context,
    pending: Vec<u8>,
    #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
    drive_cache_checkpoint: Option<DriveCacheCheckpoint>,
    #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
    drive_cache_checkpoint_hook: Option<Arc<DriveCacheCheckpointTestHook>>,
}

#[cfg(not(feature = "no-journal"))]
pub struct Journal {
    file: Option<File>,
    writer_lease: Option<File>,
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
    /// Producer-order cursor for typed observations. It is independent of the
    /// raw journal sequence so recording never transfers async writer control.
    observation_cursor: u64,
    /// Raw `journal.gap` records durably appended for oversized events but not
    /// yet projected as one typed `Gap` observation. The typed record is built
    /// outside the failing write path and enqueued through the normal producer
    /// cursor on the next observation write or at run end.
    pending_gap_observations: u64,
    /// Parent-linkage JSON fragment stamped on every observation event
    /// (`""` for root runs and children spawned without a declared node).
    observation_link: String,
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
    terminal_outcome: Option<String>,
    terminal_time: Option<String>,
    late_write_error: Option<String>,
    bytes_written: u64,
    max_bytes: u64,
    quota_exceeded: bool,
    /// Reusable per-record line scratch — avoids one allocation per event on
    /// the hot append path.
    line_scratch: String,
    /// Reused contiguous input for the one-shot chained SHA-256 path. Ring can
    /// process a known complete message faster than a fresh streaming context;
    /// the bounded record ceiling also bounds this allocation.
    hash_scratch: Vec<u8>,
    /// Reusable producer-body scratch. This is separate from `line_scratch`
    /// because the body remains borrowed while the record envelope is built.
    body_scratch: String,
    /// The previous journaled event was a `clock.read` effect: a run of
    /// consecutive clock reads (a polling loop) is recorded once, so polling
    /// `clock.mono_ms()` cannot exhaust the journal quota. Any other event
    /// clears it.
    last_was_clock_read: bool,
    /// Canonical expression links retained only when immutable source capture
    /// was explicitly enabled. Missing or ambiguous spans never produce links.
    source_node_links: Option<SourceNodeLinks>,
    /// SHA-256 of the exact bytes successfully appended through this handle.
    /// Re-reading at finalization catches same-length in-place mutation while
    /// the trusted process still holds this expected digest in memory.
    content_digest: ring::digest::Context,
    /// Ordinary observations are batched to amortize syscalls. The buffer is
    /// bounded, and lifecycle/decision/error records force a file write so
    /// live debuggers do not wait behind a hot observation stream.
    pending: Vec<u8>,
    async_enabled: bool,
    async_writer: Option<AsyncWriter>,
    async_batch: Vec<WriterEvent>,
    async_batch_events: usize,
    async_batch_owned: Vec<String>,
    async_batch_interned: Vec<String>,
    async_batch_body_bytes: usize,
    async_error: Option<String>,
    #[cfg(test)]
    full_readbacks: u64,
    #[cfg(test)]
    full_readback_bytes: u64,
    #[cfg(test)]
    async_barriers: u64,
    #[cfg(test)]
    fail_completion_sync_once: bool,
    #[cfg(test)]
    completion_cleanup_syncs: u64,
    #[cfg(test)]
    failed_commit_full_syncs: u64,
    #[cfg(test)]
    fail_journal_sync_once: bool,
    #[cfg(test)]
    fail_completion_file_sync_once: bool,
    #[cfg(test)]
    fail_completion_cleanup_sync_once: bool,
    #[cfg(test)]
    fail_completion_rename_once: bool,
    #[cfg(test)]
    fail_completion_temp_remove_once: bool,
    #[cfg(test)]
    fail_verifier_spawn_once: bool,
    #[cfg(test)]
    finalization_steps: Vec<&'static str>,
    #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
    drive_cache_checkpoint: Option<DriveCacheCheckpoint>,
    #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
    drive_cache_checkpoint_hook: Option<Arc<DriveCacheCheckpointTestHook>>,
}

#[cfg(feature = "no-journal")]
pub struct Journal;

#[cfg(feature = "no-journal")]
const _: [(); 0] = [(); std::mem::size_of::<Journal>()];
#[cfg(feature = "no-journal")]
const _: [(); 0] = [(); std::mem::size_of::<RunContext>()];

#[cfg(not(feature = "no-journal"))]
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
        #[cfg(feature = "no-journal")]
        {
            let nonce = NEXT_RUN_NONCE.fetch_add(1, Ordering::Relaxed);
            return Ok(Journal {
                file: None,
                path: project_root.join(".sema/journal-disabled"),
                staging_dir: None,
                final_dir: PathBuf::new(),
                runs_dir: PathBuf::new(),
                project: project.to_string(),
                started_at: 0.0,
                context,
                published: false,
                level: JournalLevel::Off,
                seq: 0,
                observation_cursor: 0,
                pending_gap_observations: 0,
                observation_link: String::new(),
                run_id: format!("nojournal-{}-{nonce:016x}", std::process::id()),
                prev_hash: [0; 32],
                prev_hash_hex: [b'0'; 64],
                retention_days: DEFAULT_RETENTION_DAYS,
                write_error: None,
                sink_failed: false,
                ended: false,
                finalized: false,
                final_error: None,
                terminal_outcome: None,
                terminal_time: None,
                late_write_error: None,
                bytes_written: 0,
                max_bytes: 0,
                quota_exceeded: false,
                content_digest: new_content_digest(),
                pending: Vec::new(),
                line_scratch: String::new(),
                hash_scratch: Vec::new(),
                body_scratch: String::new(),
                last_was_clock_read: false,
                source_node_links: None,
                async_enabled: false,
                async_writer: None,
                async_batch: Vec::new(),
                async_batch_events: 0,
                async_batch_owned: Vec::new(),
                async_batch_interned: Vec::new(),
                async_batch_body_bytes: 0,
                async_error: None,
                #[cfg(test)]
                full_readbacks: 0,
                #[cfg(test)]
                full_readback_bytes: 0,
                #[cfg(test)]
                async_barriers: 0,
                #[cfg(test)]
                fail_completion_sync_once: false,
                #[cfg(test)]
                completion_cleanup_syncs: 0,
                #[cfg(test)]
                failed_commit_full_syncs: 0,
                #[cfg(test)]
                fail_journal_sync_once: false,
                #[cfg(test)]
                fail_completion_file_sync_once: false,
                #[cfg(test)]
                fail_completion_cleanup_sync_once: false,
                #[cfg(test)]
                fail_completion_rename_once: false,
                #[cfg(test)]
                fail_completion_temp_remove_once: false,
                #[cfg(test)]
                fail_verifier_spawn_once: false,
                #[cfg(test)]
                finalization_steps: Vec::new(),
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                drive_cache_checkpoint: None,
                #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
                drive_cache_checkpoint_hook: None,
            });
        }
        #[cfg(not(feature = "no-journal"))]
        {
            let start = Self::ts();
            let placement = create_run_stage(project_root)?;
            let path = placement.staging_dir.join("journal.jsonl");
            let file = match create_private_file(&path, "run journal") {
                Ok(file) => file,
                Err(error) => return cleanup_failed_stage(&placement.staging_dir, error),
            };
            let lease_path = placement.staging_dir.join(RUN_WRITER_LEASE_PATH);
            let writer_lease = match create_writer_lease(&lease_path) {
                Ok(lease) => lease,
                Err(error) => {
                    drop(file);
                    return cleanup_failed_stage(&placement.staging_dir, error);
                }
            };
            let prev_hash = journal_chain_seed();
            let observation_link = context.observation_link_json();
            Ok(Journal {
                file: Some(file),
                writer_lease: Some(writer_lease),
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
                observation_cursor: 0,
                pending_gap_observations: 0,
                observation_link,
                run_id: placement.run_id,
                prev_hash,
                prev_hash_hex: hash_hex_bytes(&prev_hash),
                retention_days: DEFAULT_RETENTION_DAYS,
                write_error: None,
                sink_failed: false,
                ended: false,
                finalized: false,
                final_error: None,
                terminal_outcome: None,
                terminal_time: None,
                late_write_error: None,
                bytes_written: 0,
                max_bytes: MAX_JOURNAL_BYTES,
                quota_exceeded: false,
                content_digest: new_content_digest(),
                pending: Vec::with_capacity(WRITE_BUFFER_BYTES),
                line_scratch: String::with_capacity(512),
                hash_scratch: Vec::with_capacity(512),
                body_scratch: String::with_capacity(96),
                last_was_clock_read: false,
                source_node_links: None,
                async_enabled: false,
                async_writer: None,
                async_batch: Vec::with_capacity(ASYNC_BATCH_EVENTS),
                async_batch_events: 0,
                async_batch_owned: Vec::new(),
                async_batch_interned: Vec::new(),
                async_batch_body_bytes: 0,
                async_error: None,
                #[cfg(test)]
                full_readbacks: 0,
                #[cfg(test)]
                full_readback_bytes: 0,
                #[cfg(test)]
                async_barriers: 0,
                #[cfg(test)]
                fail_completion_sync_once: false,
                #[cfg(test)]
                completion_cleanup_syncs: 0,
                #[cfg(test)]
                failed_commit_full_syncs: 0,
                #[cfg(test)]
                fail_journal_sync_once: false,
                #[cfg(test)]
                fail_completion_file_sync_once: false,
                #[cfg(test)]
                fail_completion_cleanup_sync_once: false,
                #[cfg(test)]
                fail_completion_rename_once: false,
                #[cfg(test)]
                fail_completion_temp_remove_once: false,
                #[cfg(test)]
                fail_verifier_spawn_once: false,
                #[cfg(test)]
                finalization_steps: Vec::new(),
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                drive_cache_checkpoint: None,
                #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
                drive_cache_checkpoint_hook: None,
            })
        }
    }

    pub(crate) fn publish(
        &mut self,
        snapshot_request: Option<&SourceSnapshotRequest<'_>>,
    ) -> Result<(), String> {
        #[cfg(feature = "no-journal")]
        {
            let _ = snapshot_request;
            if self.published {
                return Err("run journal was already published".into());
            }
            self.published = true;
            return Ok(());
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.published {
                return Err("run journal was already published".into());
            }
            let staging_dir = self
                .staging_dir
                .clone()
                .ok_or_else(|| "run journal has no unpublished staging directory".to_string())?;
            self.check_with(true)?;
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
                self.level,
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
            self.source_node_links = snapshot.map(|snapshot| snapshot.node_links);
            self.published = true;
            Ok(())
        }
    }

    pub(crate) fn publish_load_failure(&mut self, stage: &str, error: &str) -> Result<(), String> {
        #[cfg(feature = "no-journal")]
        {
            let _ = (stage, error);
            self.published = true;
            self.finalized = true;
            return Ok(());
        }
        #[cfg(not(feature = "no-journal"))]
        {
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
    }

    pub fn set_level(&mut self, level: JournalLevel) {
        #[cfg(feature = "no-journal")]
        {
            let _ = level;
            self.level = JournalLevel::Off;
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if !self.published && !self.ended && !self.finalized {
                self.level = level;
            }
        }
    }
    pub fn set_retention_days(&mut self, days: u32) {
        self.retention_days = days;
    }

    fn ts() -> f64 {
        now_epoch()
    }

    /// This run's stable identifier (the "use" in EU-AI-Act period-of-use).
    pub(crate) fn run_id(&self) -> Result<&str, String> {
        Ok(&self.run_id)
    }

    pub(crate) fn observations_enabled(&self) -> bool {
        self.level != JournalLevel::Off
    }

    pub(crate) fn parent_observation(&self) -> Option<(String, String)> {
        Some((
            self.context.parent_circuit_id.clone()?,
            self.context.parent_node_id.clone()?,
        ))
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        Some(self.file_path())
    }

    /// The journal file. Journaling builds always have one; code that must also
    /// compile without journaling uses [`Journal::path`].
    pub(crate) fn file_path(&self) -> &Path {
        &self.path
    }

    /// Move post-publication journal work onto one bounded FIFO worker. The
    /// authoritative sink state is transferred, not cloned; `check`, `finish`,
    /// and `Drop` deterministically join it back into this owner.
    pub(crate) fn enable_async(&mut self) -> Result<(), String> {
        #[cfg(feature = "no-journal")]
        {
            if self.ended || self.finalized {
                return Err("cannot enable asynchronous journaling after run termination".into());
            }
            if !self.published {
                return Err("cannot enable asynchronous journaling before publication".into());
            }
            return Ok(());
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.ended || self.finalized {
                return Err("cannot enable asynchronous journaling after run termination".into());
            }
            if !self.published {
                return Err("cannot enable asynchronous journaling before publication".into());
            }
            self.async_enabled = self.level != JournalLevel::Off;
            self.start_async()
        }
    }

    fn start_async(&mut self) -> Result<(), String> {
        if !self.async_enabled || self.async_writer.is_some() || self.ended {
            return Ok(());
        }
        let state = self.take_writer_state();
        let slot = Arc::new(Mutex::new(Some(state)));
        let worker_slot = Arc::clone(&slot);
        let (sender, receiver) = sync_channel(ASYNC_QUEUE_EVENTS);
        match thread::Builder::new()
            .name("sema-journal".into())
            .spawn(move || {
                // Only a failed spawn takes the state back, and then this never runs.
                let state = worker_slot
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                state.map(|state| run_writer(state, receiver))
            }) {
            Ok(handle) => {
                self.async_writer = Some(AsyncWriter { sender, handle });
                Ok(())
            }
            Err(error) => {
                if let Ok(mut guard) = slot.lock() {
                    if let Some(state) = guard.take() {
                        self.restore_writer_state(state);
                    }
                }
                Err(format!("cannot start asynchronous run journal: {error}"))
            }
        }
    }

    fn stop_async(&mut self) {
        self.stop_async_with_checkpoint(true);
    }

    fn stop_async_for_finalization(&mut self) {
        self.stop_async_with_checkpoint(false);
    }

    fn stop_async_with_checkpoint(&mut self, join_checkpoint: bool) {
        self.flush_async_batch();
        if let Some(writer) = self.async_writer.take() {
            if writer.sender.send(WriterCommand::Stop).is_err() {
                self.async_error
                    .get_or_insert_with(|| "asynchronous run journal channel closed".into());
            }
            drop(writer.sender);
            match writer.handle.join() {
                Ok(Some(state)) => self.restore_writer_state(state),
                Ok(None) => {
                    self.async_error.get_or_insert_with(|| {
                        "asynchronous run journal worker started without its writer state".into()
                    });
                }
                Err(_) => {
                    self.async_error
                        .get_or_insert_with(|| "asynchronous run journal worker panicked".into());
                }
            }
        }
        #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
        if join_checkpoint {
            self.join_drive_cache_checkpoint();
        }
        #[cfg(not(all(target_vendor = "apple", not(feature = "no-journal"))))]
        let _ = join_checkpoint;
    }

    fn take_writer_state(&mut self) -> WriterState {
        WriterState {
            file: self.file.take(),
            path: self.path.clone(),
            seq: std::mem::take(&mut self.seq),
            prev_hash: std::mem::replace(&mut self.prev_hash, journal_chain_seed()),
            prev_hash_hex: std::mem::replace(
                &mut self.prev_hash_hex,
                hash_hex_bytes(&journal_chain_seed()),
            ),
            write_error: self.write_error.take(),
            sink_failed: std::mem::take(&mut self.sink_failed),
            bytes_written: std::mem::take(&mut self.bytes_written),
            max_bytes: std::mem::replace(&mut self.max_bytes, MAX_JOURNAL_BYTES),
            quota_exceeded: std::mem::take(&mut self.quota_exceeded),
            recorded_event_gaps: 0,
            line_scratch: std::mem::take(&mut self.line_scratch),
            cached_ts_millis: None,
            cached_ts_ascii: String::with_capacity(24),
            hash_scratch: std::mem::take(&mut self.hash_scratch),
            content_digest: std::mem::replace(&mut self.content_digest, new_content_digest()),
            pending: std::mem::take(&mut self.pending),
            #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
            drive_cache_checkpoint: self.drive_cache_checkpoint.take(),
            #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
            drive_cache_checkpoint_hook: self.drive_cache_checkpoint_hook.clone(),
        }
    }

    fn restore_writer_state(&mut self, state: WriterState) {
        self.file = state.file;
        self.seq = state.seq;
        self.prev_hash = state.prev_hash;
        self.prev_hash_hex = state.prev_hash_hex;
        self.write_error = state.write_error;
        self.sink_failed = state.sink_failed;
        self.bytes_written = state.bytes_written;
        self.max_bytes = state.max_bytes;
        self.quota_exceeded = state.quota_exceeded;
        self.line_scratch = state.line_scratch;
        self.hash_scratch = state.hash_scratch;
        self.content_digest = state.content_digest;
        self.pending = state.pending;
        self.pending_gap_observations = self
            .pending_gap_observations
            .saturating_add(state.recorded_event_gaps);
        #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
        {
            debug_assert!(self.drive_cache_checkpoint.is_none());
            self.drive_cache_checkpoint = state.drive_cache_checkpoint;
        }
    }

    #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
    fn join_drive_cache_checkpoint(&mut self) {
        if let Some(checkpoint) = self.drive_cache_checkpoint.take() {
            checkpoint.join();
        }
    }

    fn enqueue(&mut self, body: WriterBody, live: bool) {
        if !live {
            let body_bytes = match &body {
                WriterBody::Owned(body) => body.len(),
                _ => 0,
            };
            if self.async_batch_events == ASYNC_BATCH_EVENTS
                || self.async_batch_body_bytes.saturating_add(body_bytes) > MAX_EVENT_BODY_BYTES
            {
                self.flush_async_batch();
            }
            let body = match body {
                WriterBody::Owned(body) => {
                    let index = u16::try_from(self.async_batch_owned.len())
                        .expect("bounded journal batch index");
                    self.async_batch_owned.push(body);
                    BatchedWriterBody::Owned(index)
                }
                WriterBody::ObservePath => BatchedWriterBody::ObservePath,
                WriterBody::ObserveRecord => BatchedWriterBody::ObserveRecord,
                WriterBody::ModelInvokePath => BatchedWriterBody::ModelInvokePath,
                WriterBody::ModelEmbedPath => BatchedWriterBody::ModelEmbedPath,
            };
            self.async_batch.push(WriterEvent {
                body,
                ts_millis: now_epoch_millis(),
                repeats: 1,
            });
            self.async_batch_events += 1;
            self.async_batch_body_bytes += body_bytes;
            if self.async_batch_events == ASYNC_BATCH_EVENTS
                || self.async_batch_body_bytes == MAX_EVENT_BODY_BYTES
            {
                self.flush_async_batch();
            }
            return;
        }
        self.flush_async_batch();
        let command = WriterCommand::Event {
            body,
            live,
            ts_millis: now_epoch_millis(),
        };
        let sent = self
            .async_writer
            .as_ref()
            .is_some_and(|writer| writer.sender.send(command).is_ok());
        if !sent {
            self.async_error
                .get_or_insert_with(|| "asynchronous run journal channel closed".into());
            self.stop_async();
            return;
        }
        if live {
            self.async_barrier();
        }
    }

    fn enqueue_observe_boundary(&mut self) {
        self.enqueue_observe_boundary_at(now_epoch_millis());
    }

    fn enqueue_observe_boundary_at(&mut self, ts_millis: u64) {
        if self.async_batch_events == ASYNC_BATCH_EVENTS {
            self.flush_async_batch();
        }
        if let Some(event) = self.async_batch.last_mut().filter(|event| {
            matches!(event.body, BatchedWriterBody::ObserveBoundary) && event.ts_millis == ts_millis
        }) {
            debug_assert!(usize::from(event.repeats) < ASYNC_BATCH_EVENTS);
            event.repeats += 1;
        } else {
            self.async_batch.push(WriterEvent {
                body: BatchedWriterBody::ObserveBoundary,
                ts_millis,
                repeats: 1,
            });
        }
        self.async_batch_events += 1;
        if self.async_batch_events == ASYNC_BATCH_EVENTS {
            self.flush_async_batch();
        }
    }

    fn enqueue_semantic_op_at(
        &mut self,
        op: &str,
        query: &str,
        round: usize,
        rejected: bool,
        ts_millis: u64,
    ) -> bool {
        let Ok(round) = u16::try_from(round) else {
            return false;
        };
        if op.len() > SEMANTIC_BATCH_TEXT_BYTES || query.len() > SEMANTIC_BATCH_TEXT_BYTES {
            return false;
        }
        if self.async_batch_events == ASYNC_BATCH_EVENTS {
            self.flush_async_batch();
        }
        let op_present = self.async_batch_interned.iter().any(|value| value == op);
        let query_present = self.async_batch_interned.iter().any(|value| value == query);
        let mut additional_bytes = usize::from(!op_present) * op.len()
            + usize::from(!query_present && query != op) * query.len();
        if self.async_batch_body_bytes.saturating_add(additional_bytes) > MAX_EVENT_BODY_BYTES {
            self.flush_async_batch();
            additional_bytes = op.len() + usize::from(query != op) * query.len();
        }
        let op = intern_batched_text(&mut self.async_batch_interned, op);
        let query = intern_batched_text(&mut self.async_batch_interned, query);
        self.async_batch.push(WriterEvent {
            body: BatchedWriterBody::SemanticOp {
                op,
                query,
                round,
                rejected,
            },
            ts_millis,
            repeats: 1,
        });
        self.async_batch_events += 1;
        self.async_batch_body_bytes += additional_bytes;
        if self.async_batch_events == ASYNC_BATCH_EVENTS
            || self.async_batch_body_bytes == MAX_EVENT_BODY_BYTES
        {
            self.flush_async_batch();
        }
        true
    }

    fn flush_async_batch(&mut self) {
        if self.async_batch.is_empty() {
            return;
        }
        let batch = std::mem::replace(
            &mut self.async_batch,
            Vec::with_capacity(ASYNC_BATCH_EVENTS),
        );
        let owned = std::mem::take(&mut self.async_batch_owned);
        let interned = std::mem::take(&mut self.async_batch_interned);
        self.async_batch_events = 0;
        self.async_batch_body_bytes = 0;
        let sent = self.async_writer.as_ref().is_some_and(|writer| {
            writer
                .sender
                .send(WriterCommand::Batch(WriterBatch {
                    events: batch,
                    owned,
                    interned,
                }))
                .is_ok()
        });
        if !sent {
            self.async_error
                .get_or_insert_with(|| "asynchronous run journal batch channel closed".into());
        }
    }

    fn async_barrier(&mut self) {
        self.flush_async_batch();
        let Some(writer) = self.async_writer.as_ref() else {
            return;
        };
        #[cfg(test)]
        {
            self.async_barriers += 1;
        }
        let (sender, receiver) = sync_channel(1);
        if writer.sender.send(WriterCommand::Barrier(sender)).is_err() {
            self.async_error
                .get_or_insert_with(|| "asynchronous run journal barrier send failed".into());
            self.stop_async();
            return;
        }
        match receiver.recv() {
            Ok(Some(error)) => {
                self.async_error.get_or_insert(error);
                self.stop_async();
            }
            Ok(None) => {}
            Err(_) => {
                self.async_error
                    .get_or_insert_with(|| "asynchronous run journal barrier failed".into());
                self.stop_async();
            }
        }
    }

    #[cfg(test)]
    fn panic_async_writer(&mut self) {
        if let Some(writer) = self.async_writer.as_ref() {
            let _ = writer.sender.send(WriterCommand::Panic);
        }
    }

    fn reject_terminal_write(&mut self, operation: &str) -> bool {
        if !self.ended && !self.finalized {
            return false;
        }
        self.late_write_error.get_or_insert_with(|| {
            format!("journal.finalized: rejected {operation} after run termination")
        });
        true
    }

    // ------------------------------------------------------------------
    // Base event trail (minimal+). Cheap: `seq` + epoch `ts` only.
    // ------------------------------------------------------------------

    /// Append one base event: `{seq, ts, kind, ...fields}`. Emitted at every
    /// level except `off`. Hot-path friendly — no ISO conversion.
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub fn record(&mut self, kind: &str, fields: &[(&str, String)]) {
        #[cfg(feature = "no-journal")]
        {
            let _ = (kind, fields);
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("record") {
                return;
            }
            if self.level == JournalLevel::Off {
                return;
            }
            let live = record_needs_live_flush(kind, fields);
            let mut body = std::mem::take(&mut self.body_scratch);
            body.clear();
            body.reserve(kind.len() + fields.len() * 32 + 9);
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
            self.write(&body, live);
            self.body_scratch = body;
        }
    }

    /// Record an event with a canonical source/AST pair when the captured
    /// expression span resolves uniquely. Capture-off and ambiguous spans keep
    /// the historical event bytes instead of inventing an identity.
    pub(crate) fn record_at(
        &mut self,
        kind: &str,
        fields: &[(&str, String)],
        module_id: &str,
        span: Span,
    ) {
        let link = self
            .source_node_links
            .as_ref()
            .and_then(|links| links.get(module_id, span))
            .map(|link| (link.source_id.clone(), link.node_id.clone()));
        let Some((source_id, node_id)) = link else {
            self.record(kind, fields);
            return;
        };
        if self.reject_terminal_write("linked record") || self.level == JournalLevel::Off {
            return;
        }
        let live = record_needs_live_flush(kind, fields);
        let mut body = std::mem::take(&mut self.body_scratch);
        body.clear();
        body.reserve(kind.len() + fields.len() * 32 + source_id.len() + node_id.len() + 43);
        body.push_str("\"kind\":\"");
        json::escape_into(&mut body, kind);
        body.push('"');
        for (key, value) in fields {
            body.push_str(",\"");
            json::escape_into(&mut body, key);
            body.push_str("\":\"");
            json::escape_into(&mut body, value);
            body.push('"');
        }
        body.push_str(",\"source_id\":\"");
        body.push_str(&source_id);
        body.push_str("\",\"node_id\":\"");
        body.push_str(&node_id);
        body.push('"');
        self.write(&body, live);
        self.body_scratch = body;
    }

    /// Append one exact-schema RT-17 observation through the authoritative
    /// per-run SHA-256 chain. The independent producer-order cursor advances
    /// before enqueue without transferring ownership from the async writer.
    pub(crate) fn record_observation(
        &mut self,
        circuit_id: &str,
        module_span: Option<(&str, Span)>,
        payload: ObservationPayload,
        record: ObservationRecord,
    ) -> Result<(), String> {
        self.record_observations(circuit_id, module_span, [(payload, record)])
    }

    /// Append one logical producer batch as one chained journal event. A sink
    /// abort can therefore leave only a truncated event, never a valid prefix
    /// of the producer topology. The debugger expands the bounded array after
    /// the containing event passes chain and schema validation.
    pub(crate) fn record_observations<const N: usize>(
        &mut self,
        circuit_id: &str,
        module_span: Option<(&str, Span)>,
        records: [(ObservationPayload, ObservationRecord); N],
    ) -> Result<(), String> {
        self.record_observation_batch(circuit_id, module_span, records)
    }

    /// Runtime-width sibling of [`Journal::record_observations`] for producer
    /// batches whose record count is only known at fan-out time (for example
    /// per-member work-dependency edges). The whole batch still occupies one
    /// chained event; a batch that exceeds the record or byte ceiling fails
    /// closed as a typed error instead of publishing a valid prefix.
    pub(crate) fn record_observation_batch<I>(
        &mut self,
        circuit_id: &str,
        module_span: Option<(&str, Span)>,
        records: I,
    ) -> Result<(), String>
    where
        I: IntoIterator<Item = (ObservationPayload, ObservationRecord)>,
        I::IntoIter: ExactSizeIterator,
    {
        let records = records.into_iter();
        let record_count = records.len();
        if self.level == JournalLevel::Off {
            return Ok(());
        }
        if record_count > MAX_OBSERVATION_BATCH_RECORDS {
            return Err(format!(
                "observation batch exceeds the {MAX_OBSERVATION_BATCH_RECORDS} record limit"
            ));
        }
        self.flush_pending_gap_observation()?;
        let source_link = module_span
            .and_then(|(module, span)| self.source_node_links.as_ref()?.get(module, span))
            .map(|link| (link.source_id.as_str(), link.node_id.as_str()));
        let first_cursor = self.observation_cursor;
        let mut encoded = Vec::with_capacity(record_count);
        for (index, (payload, record)) in records.enumerate() {
            let offset = u64::try_from(index)
                .ok()
                .and_then(|value| value.checked_add(1))
                .ok_or_else(|| "observation batch index exhausted its u64 range".to_string())?;
            let next_cursor = first_cursor
                .checked_add(offset)
                .ok_or_else(|| "observation cursor exhausted its u64 range".to_string())?;
            let observation = ObservationV1 {
                cursor: next_cursor,
                run_id: &self.run_id,
                circuit_id,
                source_link,
                payload,
                record,
            }
            .to_json()?;
            encoded.push(observation);
        }
        if encoded.is_empty() {
            return Ok(());
        }
        let final_cursor = first_cursor
            .checked_add(
                u64::try_from(record_count)
                    .map_err(|_| "observation batch length exhausted its u64 range".to_string())?,
            )
            .ok_or_else(|| "observation cursor exhausted its u64 range".to_string())?;
        let mut body = if record_count == 1 {
            format!(
                "\"kind\":\"observation\",\"observation\":{}",
                encoded.pop().expect("one encoded observation")
            )
        } else {
            format!(
                "\"kind\":\"observation.batch\",\"observations\":[{}]",
                encoded.join(",")
            )
        };
        body.push_str(&self.observation_link);
        if body.len() > MAX_EVENT_BODY_BYTES {
            return Err(format!(
                "observation batch exceeds the {MAX_EVENT_BODY_BYTES} byte producer limit"
            ));
        }
        self.observation_cursor = final_cursor;
        self.write(&body, true);
        self.observation_write_health()
    }

    /// Surface only hard sink failures to observation producers. A sticky
    /// oversized-event error keeps the append path healthy (the raw journal
    /// carries a `journal.gap` record and the typed stream a `Gap`
    /// observation), and still fails the run at `check`/`finish`.
    fn observation_write_health(&mut self) -> Result<(), String> {
        if let Some(error) = self.async_error.as_ref().or(self.late_write_error.as_ref()) {
            return Err(error.clone());
        }
        if self.sink_failed || self.quota_exceeded {
            return Err(self
                .write_error
                .clone()
                .unwrap_or_else(|| "run journal sink failed".to_string()));
        }
        Ok(())
    }

    /// Project raw `journal.gap(event_too_large)` semantics as one typed
    /// `Gap` observation, built outside the failing write path: the raw gap
    /// is already durably chained, so this counts only events the journal
    /// proved it replaced — never an invented total. Quota gaps are terminal
    /// (no later write can fit) and therefore stay raw-only. The pending
    /// count survives a failed flush instead of being silently dropped.
    fn flush_pending_gap_observation(&mut self) -> Result<(), String> {
        if self.pending_gap_observations == 0 {
            return Ok(());
        }
        let lost_records = self.pending_gap_observations;
        let next_cursor = self
            .observation_cursor
            .checked_add(1)
            .ok_or_else(|| "observation cursor exhausted its u64 range".to_string())?;
        let observation = ObservationV1 {
            cursor: next_cursor,
            run_id: &self.run_id,
            circuit_id: &self.run_id,
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Gap {
                reason: "event_too_large".into(),
                lost_records,
            },
        }
        .to_json()?;
        let mut body = format!("\"kind\":\"observation\",\"observation\":{observation}");
        body.push_str(&self.observation_link);
        self.observation_cursor = next_cursor;
        self.write(&body, true);
        self.observation_write_health()?;
        self.pending_gap_observations = 0;
        Ok(())
    }

    /// Hot effect-boundary variant. Effect paths are already borrowed by the
    /// checker; spelling the fixed envelope directly avoids rescanning the
    /// invariant `kind` and field name at every boundary without changing the
    /// serialized event contract.
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub(crate) fn record_effect_path(&mut self, path: &str) {
        #[cfg(feature = "no-journal")]
        {
            let _ = path;
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("effect record") {
                return;
            }
            if self.level == JournalLevel::Off {
                return;
            }
            match path {
                "observe.record" => self.write_body(WriterBody::ObservePath, false),
                "model.invoke" => self.write_body(WriterBody::ModelInvokePath, false),
                "model.embed" => self.write_body(WriterBody::ModelEmbedPath, false),
                // Consecutive clock reads with nothing journaled in between are
                // one record (LANGUAGE §3.6): the effect carries no value, so
                // repeats add no information, only quota pressure.
                "clock.read" if self.last_was_clock_read => {}
                _ => {
                    let mut body = std::mem::take(&mut self.body_scratch);
                    body.clear();
                    body.reserve(path.len() + 27);
                    body.push_str("\"kind\":\"effect\",\"path\":\"");
                    json::escape_into(&mut body, path);
                    body.push('"');
                    self.write(&body, false);
                    self.body_scratch = body;
                    self.last_was_clock_read = path == "clock.read";
                }
            }
        }
    }

    /// The observation sink is the densest static effect in real traces. Keep
    /// its JSON bytes identical while avoiding generic field iteration and
    /// escape scans for a compile-time-known spelling.
    #[cfg(test)]
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub(crate) fn record_observe_record(&mut self) {
        #[cfg(not(feature = "no-journal"))]
        if !self.reject_terminal_write("observation record") && self.level != JournalLevel::Off {
            self.write_body(WriterBody::ObserveRecord, false);
        }
    }

    /// Record the admitted `observe.record` effect and its sink operation as
    /// one producer boundary. Both public records retain their order, bodies,
    /// chain entries, and occurrence millisecond while the hot producer avoids
    /// a second clock read and a second enqueue decision.
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub(crate) fn record_observe_boundary(&mut self) {
        #[cfg(not(feature = "no-journal"))]
        if !self.reject_terminal_write("observation boundary") && self.level != JournalLevel::Off {
            self.last_was_clock_read = false;
            if self.async_writer.is_some() {
                self.enqueue_observe_boundary();
            } else {
                let ts_millis = now_epoch_millis();
                let mut state = self.take_writer_state();
                state.write_observe_boundaries(1, ts_millis);
                self.restore_writer_state(state);
            }
        }
    }

    /// The semantic inference loop emits this fixed field shape densely. Build
    /// its exact public JSON body once and move it to the writer, avoiding four
    /// temporary field strings plus the generic record body's second copy.
    pub(crate) fn record_semantic_op(
        &mut self,
        op: &str,
        query: &str,
        round: usize,
        rejected: bool,
    ) {
        if self.reject_terminal_write("semantic operation record")
            || self.level == JournalLevel::Off
        {
            return;
        }
        self.last_was_clock_read = false;
        let query_end = query
            .char_indices()
            .nth(120)
            .map_or(query.len(), |(index, _)| index);
        let query = &query[..query_end];
        if self.async_writer.is_some()
            && u16::try_from(round).is_ok()
            && op.len() <= SEMANTIC_BATCH_TEXT_BYTES
            && query.len() <= SEMANTIC_BATCH_TEXT_BYTES
        {
            let enqueued =
                self.enqueue_semantic_op_at(op, query, round, rejected, now_epoch_millis());
            debug_assert!(enqueued);
            return;
        }
        let mut body = String::with_capacity(op.len() + query.len() + 80);
        append_semantic_op_body(&mut body, op, query, round as u64, rejected);
        self.write_body(WriterBody::Owned(body), false);
    }

    #[cfg_attr(feature = "no-journal", inline(always))]
    pub fn record_value(&mut self, kind: &str, name: &str, value: &Value) {
        #[cfg(feature = "no-journal")]
        {
            let _ = (kind, name, value);
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("value record") {
                return;
            }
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
    }

    // ------------------------------------------------------------------
    // Decision & lifecycle records (standard+). Carry an ISO-8601 timestamp so
    // an individual AI-assisted decision is reconstructable post-hoc (Art. 12).
    // ------------------------------------------------------------------

    /// A governed decision the system took (`model.invoke`, `policy`, `degrade`,
    /// supervision `restart`/`fallback`/`heal`). The `decision` label plus fields
    /// are the reconstructable rationale that led to an outcome.
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub fn decision(&mut self, decision: &str, fields: &[(&str, String)]) {
        #[cfg(feature = "no-journal")]
        {
            let _ = (decision, fields);
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("decision record") {
                return;
            }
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
    }

    /// A **substantial modification** to the running system (EU AI Act Art. 12(a))
    /// — e.g. an accepted self-`heal` patch. Always carries ISO time.
    #[cfg_attr(feature = "no-journal", inline(always))]
    pub fn modification(&mut self, what: &str, fields: &[(&str, String)]) {
        #[cfg(feature = "no-journal")]
        {
            let _ = (what, fields);
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("modification record") {
                return;
            }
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
    }

    /// Start-of-run marker (period-of-use start). In `audit` this doubles as the
    /// compliance header: run id, retention, level, and toolchain version.
    pub fn run_start(&mut self, project: &str, version: &str) {
        #[cfg(feature = "no-journal")]
        {
            let _ = (project, version);
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("run start") {
                return;
            }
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
    }

    /// End-of-run marker (period-of-use end) with the outcome and final seq.
    #[cfg(test)]
    pub fn run_end(&mut self, outcome: &str) {
        self.run_end_with_checkpoint(outcome, true);
    }

    fn run_end_for_finalization(&mut self, outcome: &str) {
        self.run_end_with_checkpoint(outcome, false);
    }

    fn run_end_with_checkpoint(&mut self, outcome: &str, join_checkpoint: bool) {
        #[cfg(feature = "no-journal")]
        {
            let _ = outcome;
            let _ = join_checkpoint;
            self.ended = true;
            return;
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.reject_terminal_write("run end") {
                return;
            }
            self.stop_async_with_checkpoint(join_checkpoint);
            // Publish any pending typed gap before the terminal record; sink
            // health still surfaces through `check`/`finish`, so a failed
            // flush here is not silently swallowed.
            let _ = self.flush_pending_gap_observation();
            if self.level < JournalLevel::Standard {
                self.ended = true;
                return;
            }
            let time = iso8601(Self::ts());
            let body = format!(
            "\"kind\":\"run.end\",\"time\":\"{}\",\"run_id\":\"{}\",\"outcome\":\"{}\",\"events\":{}",
            time,
            json::escape(&self.run_id),
            json::escape(outcome),
            self.seq,
        );
            self.write(&body, true);
            self.terminal_outcome = Some(outcome.to_string());
            self.terminal_time = Some(time);
            self.ended = true;
        }
    }

    pub(crate) fn check(&mut self) -> Result<(), String> {
        self.check_with(false)
    }

    fn check_with(&mut self, durable_commit_follows: bool) -> Result<(), String> {
        if self.finalized {
            return self
                .final_error
                .clone()
                .or_else(|| self.late_write_error.clone())
                .map_or(Ok(()), Err);
        }
        let restart = self.async_writer.is_some() && !self.ended;
        self.stop_async();
        self.flush_pending();
        let mut first_error = self
            .async_error
            .clone()
            .or_else(|| self.write_error.clone());
        if let Some(file) = self.file.as_mut() {
            if let Err(error) = file.flush() {
                first_error.get_or_insert_with(|| {
                    format!("cannot flush run journal {}: {error}", self.path.display())
                });
            }
            #[cfg(test)]
            let sync_result =
                if durable_commit_follows && std::mem::take(&mut self.fail_journal_sync_once) {
                    Err(std::io::Error::other("injected run journal sync failure"))
                } else {
                    sync_journal(file, durable_commit_follows)
                };
            #[cfg(not(test))]
            let sync_result = sync_journal(file, durable_commit_follows);
            #[cfg(test)]
            if sync_result.is_ok() && durable_commit_follows {
                self.finalization_steps.push("journal_fsync");
            }
            if let Err(error) = sync_result {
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
        if first_error.is_none() && restart {
            if let Err(error) = self.start_async() {
                first_error = Some(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn drain_for_finalization(&mut self) -> Result<(), String> {
        self.stop_async_for_finalization();
        self.flush_writer_state();
        let mut first_error = self
            .async_error
            .clone()
            .or_else(|| self.write_error.clone());
        if let Some(file) = self.file.as_mut() {
            if let Err(error) = file.flush() {
                first_error.get_or_insert_with(|| {
                    format!("cannot flush run journal {}: {error}", self.path.display())
                });
            }
        } else {
            first_error.get_or_insert_with(|| "run journal handle is unavailable".to_string());
        }
        first_error.map_or(Ok(()), Err)
    }

    pub(crate) fn finish(&mut self, outcome: &str) -> Result<(), String> {
        #[cfg(feature = "no-journal")]
        {
            let _ = outcome;
            self.ended = true;
            self.finalized = true;
            return Ok(());
        }
        #[cfg(not(feature = "no-journal"))]
        {
            if self.finalized {
                return self
                    .final_error
                    .clone()
                    .or_else(|| self.late_write_error.clone())
                    .map_or(Ok(()), Err);
            }
            #[cfg(test)]
            self.finalization_steps.clear();
            self.run_end_for_finalization(outcome);
            let mut first_error = self.drain_for_finalization().err();
            #[cfg(test)]
            {
                self.full_readbacks += 1;
            }
            if first_error.is_none() {
                if let Err(error) = self.verify_and_write_completion(outcome) {
                    first_error = Some(error);
                }
            } else {
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                self.join_drive_cache_checkpoint();
                let verification = self.file.as_ref().map_or_else(
                    || Err("run journal handle is unavailable for verification".to_string()),
                    |file| {
                        verify_content_digest(
                            file,
                            &self.path,
                            &self.content_digest,
                            self.bytes_written,
                        )
                    },
                );
                match verification {
                    Ok(bytes) => {
                        #[cfg(test)]
                        {
                            self.full_readback_bytes += bytes;
                        }
                        #[cfg(not(test))]
                        let _ = bytes;
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
            if first_error.is_some() {
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                self.join_drive_cache_checkpoint();
                if let Some(file) = self.file.as_ref() {
                    #[cfg(test)]
                    {
                        self.failed_commit_full_syncs += 1;
                    }
                    if let Err(error) = full_sync_file(file) {
                        let error = format!(
                            "cannot fully sync failed run journal {}: {error}",
                            self.path.display()
                        );
                        if let Some(first) = first_error.as_mut() {
                            first.push_str("; ");
                            first.push_str(&error);
                        }
                    }
                }
            }
            self.file.take();
            if let Err(error) = self.release_writer_lease() {
                if let Some(first) = first_error.as_mut() {
                    first.push_str("; ");
                    first.push_str(&error);
                } else {
                    first_error = Some(error);
                }
            }
            self.finalized = true;
            self.final_error = first_error.clone();
            first_error.map_or(Ok(()), Err)
        }
    }

    fn release_writer_lease(&mut self) -> Result<(), String> {
        let Some(lease) = self.writer_lease.take() else {
            return Ok(());
        };
        let path = self.final_dir.join(RUN_WRITER_LEASE_PATH);
        fs::remove_file(&path).map_err(|error| {
            format!("cannot remove run writer lease {}: {error}", path.display())
        })?;
        drop(lease);
        sync_directory(&self.final_dir, "writer lease directory")
    }

    fn verify_and_write_completion(&mut self, outcome: &str) -> Result<(), String> {
        let path = self.path.clone();
        let expected = self.content_digest.clone();
        let expected_bytes = self.bytes_written;
        let verifier_file = self
            .file
            .as_ref()
            .ok_or_else(|| "run journal handle is unavailable for verification".to_string())?
            .try_clone()
            .map_err(|error| format!("cannot clone run journal for verification: {error}"))?;
        #[cfg(test)]
        let fail_journal_sync = std::mem::take(&mut self.fail_journal_sync_once);
        #[cfg(not(test))]
        let fail_journal_sync = false;
        #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
        let checkpoint = Arc::new(Mutex::new(self.drive_cache_checkpoint.take()));
        #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
        let verifier_checkpoint = Arc::clone(&checkpoint);
        let spawn_verifier = || {
            thread::Builder::new()
                .name("sema-journal-verify".into())
                .spawn(move || {
                    #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                    join_drive_cache_checkpoint_slot(&verifier_checkpoint);
                    sync_and_verify_content(
                        &verifier_file,
                        &path,
                        &expected,
                        expected_bytes,
                        fail_journal_sync,
                    )
                })
        };
        #[cfg(test)]
        let verifier = if std::mem::take(&mut self.fail_verifier_spawn_once) {
            Err(std::io::Error::other(
                "injected journal verifier spawn failure",
            ))
        } else {
            spawn_verifier()
        };
        #[cfg(not(test))]
        let verifier = spawn_verifier();
        let Ok(verifier) = verifier else {
            #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
            join_drive_cache_checkpoint_slot(&checkpoint);
            let file = self
                .file
                .as_ref()
                .ok_or_else(|| "run journal handle is unavailable for verification".to_string())?;
            let readback = sync_and_verify_content(
                file,
                &self.path,
                &self.content_digest,
                self.bytes_written,
                fail_journal_sync,
            );
            #[cfg(test)]
            self.finalization_steps.push("serial_sync_identity_digest");
            let staged = self.stage_completion(outcome, self.bytes_written);
            #[cfg(test)]
            if staged.is_ok() {
                self.finalization_steps.push("serial_completion_stage");
            }
            return self.complete_finalization(readback, staged, false);
        };
        let staged = self.stage_completion(outcome, self.bytes_written);
        let readback = match verifier.join() {
            Ok(readback) => readback,
            Err(_) => {
                return Err(self.verification_failure(
                    staged,
                    "run journal verification worker panicked".to_string(),
                ));
            }
        };
        self.complete_finalization(readback, staged, true)
    }

    fn complete_finalization(
        &mut self,
        readback: FinalReadback,
        staged: Result<StagedCompletion, String>,
        record_parallel_readback: bool,
    ) -> Result<(), String> {
        #[cfg(test)]
        if record_parallel_readback {
            if matches!(
                &readback,
                FinalReadback::VerificationFailed(_) | FinalReadback::Verified(_)
            ) {
                self.finalization_steps.push("journal_fsync");
            }
            if matches!(&readback, FinalReadback::Verified(_)) {
                self.finalization_steps.push("verification");
            }
        }
        #[cfg(not(test))]
        let _ = record_parallel_readback;
        let bytes = match readback {
            FinalReadback::SyncFailed(error) | FinalReadback::VerificationFailed(error) => {
                return Err(self.verification_failure(staged, error));
            }
            FinalReadback::Verified(bytes) if bytes == self.bytes_written => bytes,
            FinalReadback::Verified(bytes) => {
                let error = format!(
                    "run journal readback length changed: expected {}, read {bytes}",
                    self.bytes_written
                );
                return Err(self.verification_failure(staged, error));
            }
        };
        #[cfg(test)]
        {
            self.full_readback_bytes += bytes;
        }
        #[cfg(not(test))]
        let _ = bytes;
        let prepared = self.sync_staged_completion(staged?)?;
        #[cfg(test)]
        self.finalization_steps.push("completion_fullsync");
        self.publish_completion(prepared)
    }

    fn verification_failure(
        &mut self,
        staged: Result<StagedCompletion, String>,
        error: String,
    ) -> String {
        let staged = match staged {
            Ok(staged) => staged,
            Err(preparation) => return format!("{error}; {preparation}"),
        };
        match self.discard_staged_completion(staged) {
            Ok(()) => error,
            Err(cleanup) => format!("{error}; {cleanup}"),
        }
    }

    fn stage_completion(
        &mut self,
        outcome: &str,
        journal_bytes: u64,
    ) -> Result<StagedCompletion, String> {
        let (status, recorded_outcome, finished_at) = if self.level >= JournalLevel::Standard {
            let recorded_outcome = self
                .terminal_outcome
                .as_deref()
                .ok_or_else(|| "terminal run outcome was not journaled".to_string())?;
            if recorded_outcome != outcome {
                return Err("terminal run outcome changed during finalization".into());
            }
            let finished_at = self
                .terminal_time
                .as_deref()
                .ok_or_else(|| "terminal run time was not journaled".to_string())?;
            (
                terminal_status(recorded_outcome)?,
                format!("\"{}\"", json::escape(recorded_outcome)),
                format!("\"{}\"", json::escape(finished_at)),
            )
        } else {
            ("unrecorded", "null".to_string(), "null".to_string())
        };
        let manifest_path = self.final_dir.join("manifest.json");
        let (manifest_bytes, manifest_sha256) = digest_file(
            &manifest_path,
            MAX_RUN_MANIFEST_BYTES as u64,
            "run manifest",
        )?;
        let journal_sha256 = hex_digest(self.content_digest.clone().finish().as_ref());
        let final_hash = std::str::from_utf8(&self.prev_hash_hex)
            .map_err(|_| "journal hash chain head is not ASCII hex".to_string())?;
        let completion = format!(
            "{{\"schema\":\"{RUN_COMPLETION_SCHEMA}\",\"run_id\":\"{}\",\"status\":\"{status}\",\"outcome\":{recorded_outcome},\"journal_level\":\"{}\",\"finished_at\":{finished_at},\"manifest\":{{\"path\":\"manifest.json\",\"bytes\":{manifest_bytes},\"sha256\":\"{manifest_sha256}\"}},\"journal\":{{\"path\":\"journal.jsonl\",\"bytes\":{journal_bytes},\"sha256\":\"{journal_sha256}\",\"events\":{},\"final_hash\":\"{final_hash}\"}}}}\n",
            json::escape(&self.run_id),
            self.level.label(),
            self.seq,
        );
        if completion.len() as u64 > MAX_RUN_COMPLETION_BYTES {
            return Err(format!(
                "run completion exceeds the {MAX_RUN_COMPLETION_BYTES}-byte limit"
            ));
        }
        let temporary = self.final_dir.join(".completion.tmp");
        let final_path = self.final_dir.join(RUN_COMPLETION_PATH);
        let mut file = create_private_file(&temporary, "run completion")?;
        let persisted = file
            .write_all(completion.as_bytes())
            .and_then(|_| file.flush());
        if let Err(error) = persisted {
            drop(file);
            let persistence = format!(
                "cannot persist run completion {}: {error}",
                temporary.display()
            );
            return Err(match self.cleanup_temporary_completion(&temporary) {
                Ok(()) => persistence,
                Err(cleanup) => format!("{persistence}; {cleanup}"),
            });
        }
        Ok(StagedCompletion {
            file,
            temporary,
            final_path,
            bytes: completion.len() as u64,
            sha256: hex_digest(&Sha256::digest(completion.as_bytes())),
        })
    }

    fn sync_staged_completion(
        &mut self,
        staged: StagedCompletion,
    ) -> Result<PreparedCompletion, String> {
        let StagedCompletion {
            file,
            temporary,
            final_path,
            bytes,
            sha256,
        } = staged;
        #[cfg(all(test, target_vendor = "apple", not(feature = "no-journal")))]
        if let Some(hook) = self.drive_cache_checkpoint_hook.as_ref() {
            let _ = hook.completion_syncing.send(());
        }
        #[cfg(test)]
        let persisted = if std::mem::take(&mut self.fail_completion_file_sync_once) {
            Err(std::io::Error::other(
                "injected run completion file sync failure",
            ))
        } else {
            full_sync_file(&file)
        };
        #[cfg(not(test))]
        let persisted = full_sync_file(&file);
        if let Err(error) = persisted {
            drop(file);
            let persistence = format!(
                "cannot persist run completion {}: {error}",
                temporary.display()
            );
            return Err(match self.cleanup_temporary_completion(&temporary) {
                Ok(()) => persistence,
                Err(cleanup) => format!("{persistence}; {cleanup}"),
            });
        }
        Ok(PreparedCompletion {
            file,
            temporary,
            final_path,
            bytes,
            sha256,
        })
    }

    fn publish_completion(&mut self, prepared: PreparedCompletion) -> Result<(), String> {
        let identity = self.file.as_ref().map_or_else(
            || Err("run journal handle is unavailable before completion publish".to_string()),
            |file| verify_open_file(file, &self.path, self.bytes_written),
        );
        if let Err(error) = identity {
            return Err(match self.discard_completion(prepared) {
                Ok(()) => error,
                Err(cleanup) => format!("{error}; {cleanup}"),
            });
        }
        if let Err(error) = verify_bound_completion(&prepared, &prepared.temporary) {
            return Err(match self.discard_completion(prepared) {
                Ok(()) => error,
                Err(cleanup) => format!("{error}; {cleanup}"),
            });
        }
        #[cfg(test)]
        let renamed = if std::mem::take(&mut self.fail_completion_rename_once) {
            Err(std::io::Error::other(
                "injected run completion rename failure",
            ))
        } else {
            fs::rename(&prepared.temporary, &prepared.final_path)
        };
        #[cfg(not(test))]
        let renamed = fs::rename(&prepared.temporary, &prepared.final_path);
        if let Err(error) = renamed {
            let primary = format!(
                "cannot atomically publish run completion {}: {error}",
                prepared.final_path.display()
            );
            return Err(match self.discard_completion(prepared) {
                Ok(()) => primary,
                Err(cleanup) => format!("{primary}; {cleanup}"),
            });
        }
        #[cfg(test)]
        self.finalization_steps.push("completion_rename");
        #[cfg(test)]
        let published_sync = if std::mem::take(&mut self.fail_completion_sync_once) {
            Err("injected completed run directory sync failure".to_string())
        } else {
            self.verify_and_sync_published_completion(&prepared)
        };
        #[cfg(not(test))]
        let published_sync = self.verify_and_sync_published_completion(&prepared);
        if let Err(error) = published_sync {
            let removal = fs::remove_file(&prepared.final_path).map_err(|cleanup| {
                format!(
                    "cannot remove uncommitted run completion {}: {cleanup}",
                    prepared.final_path.display()
                )
            });
            #[cfg(test)]
            {
                self.completion_cleanup_syncs += 1;
            }
            let cleanup_sync = sync_directory(&self.final_dir, "completion rollback directory");
            return match (removal, cleanup_sync) {
                (Ok(()), Ok(())) => Err(error),
                (removal, cleanup_sync) => Err(format!(
                    "{error}; completion rollback failed: {}; {}",
                    removal.err().unwrap_or_else(|| "file removed".into()),
                    cleanup_sync
                        .err()
                        .unwrap_or_else(|| "directory synced".into())
                )),
            };
        }
        #[cfg(test)]
        self.finalization_steps.push("directory_fullsync");
        Ok(())
    }

    fn verify_and_sync_published_completion(
        &self,
        prepared: &PreparedCompletion,
    ) -> Result<(), String> {
        let journal = self.file.as_ref().ok_or_else(|| {
            "run journal handle is unavailable after completion publish".to_string()
        })?;
        verify_open_file(journal, &self.path, self.bytes_written)?;
        verify_bound_completion(prepared, &prepared.final_path)?;
        sync_directory(&self.final_dir, "completed run directory")?;
        verify_bound_completion(prepared, &prepared.final_path)
    }

    fn discard_completion(&mut self, prepared: PreparedCompletion) -> Result<(), String> {
        drop(prepared.file);
        self.cleanup_temporary_completion(&prepared.temporary)
    }

    fn discard_staged_completion(&mut self, staged: StagedCompletion) -> Result<(), String> {
        drop(staged.file);
        self.cleanup_temporary_completion(&staged.temporary)
    }

    fn cleanup_temporary_completion(&mut self, temporary: &Path) -> Result<(), String> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_completion_temp_remove_once) {
            return Err("injected temporary completion removal failure".to_string());
        }
        fs::remove_file(temporary).map_err(|error| {
            format!(
                "cannot remove unverified run completion {}: {error}",
                temporary.display()
            )
        })?;
        #[cfg(test)]
        {
            self.completion_cleanup_syncs += 1;
        }
        #[cfg(test)]
        if std::mem::take(&mut self.fail_completion_cleanup_sync_once) {
            return Err("injected unverified completion cleanup sync failure".to_string());
        }
        sync_directory(&self.final_dir, "unverified completion cleanup directory")
    }

    // ------------------------------------------------------------------
    // Writer: prepends seq+ts and appends the manifest-required hash chain.
    // ------------------------------------------------------------------

    fn write(&mut self, body: &str, live: bool) {
        self.write_body(WriterBody::Owned(body.to_string()), live);
    }

    fn write_body(&mut self, body: WriterBody, live: bool) {
        if self.reject_terminal_write("journal write") {
            return;
        }
        self.last_was_clock_read = false;
        let oversized = body.as_str().len() > MAX_EVENT_BODY_BYTES;
        if self.async_writer.is_some() && !oversized {
            self.enqueue(body, live);
            return;
        }
        let restart = self.async_writer.is_some();
        if restart {
            self.stop_async();
        }
        let mut state = self.take_writer_state();
        state.write(body.as_str(), live, now_epoch_millis());
        self.restore_writer_state(state);
        if restart {
            if let Err(error) = self.start_async() {
                self.async_error.get_or_insert(error);
            }
        }
    }

    fn flush_writer_state(&mut self) -> bool {
        let mut state = self.take_writer_state();
        let flushed = state.flush_pending();
        self.restore_writer_state(state);
        flushed
    }

    fn flush_pending(&mut self) -> bool {
        self.stop_async();
        self.flush_writer_state()
    }
}

#[cfg(feature = "no-journal")]
impl Journal {
    pub(crate) fn new_pending(
        _project_root: &Path,
        _project: &str,
        _context: RunContext,
    ) -> Result<Journal, String> {
        Ok(Journal)
    }

    pub(crate) fn publish(
        &mut self,
        _snapshot_request: Option<&SourceSnapshotRequest<'_>>,
    ) -> Result<(), String> {
        Ok(())
    }

    pub(crate) fn publish_load_failure(
        &mut self,
        _stage: &str,
        _error: &str,
    ) -> Result<(), String> {
        Ok(())
    }

    #[inline(always)]
    pub fn set_level(&mut self, _level: JournalLevel) {}

    #[inline(always)]
    pub fn set_retention_days(&mut self, _days: u32) {}

    pub(crate) fn run_id(&self) -> Result<&str, String> {
        Err("JournalUnavailable: this Sema binary was compiled with no-journal".into())
    }

    #[inline(always)]
    pub(crate) fn observations_enabled(&self) -> bool {
        false
    }

    pub(crate) fn parent_observation(&self) -> Option<(String, String)> {
        None
    }

    pub(crate) fn path(&self) -> Option<&Path> {
        None
    }

    pub(crate) fn enable_async(&mut self) -> Result<(), String> {
        Ok(())
    }

    #[inline(always)]
    pub fn record(&mut self, _kind: &str, _fields: &[(&str, String)]) {}

    #[inline(always)]
    pub(crate) fn record_at(
        &mut self,
        _kind: &str,
        _fields: &[(&str, String)],
        _module_id: &str,
        _span: Span,
    ) {
    }

    #[inline(always)]
    pub(crate) fn record_observation(
        &mut self,
        _circuit_id: &str,
        _module_span: Option<(&str, Span)>,
        _payload: ObservationPayload,
        _record: ObservationRecord,
    ) -> Result<(), String> {
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn record_observations<const N: usize>(
        &mut self,
        _circuit_id: &str,
        _module_span: Option<(&str, Span)>,
        _records: [(ObservationPayload, ObservationRecord); N],
    ) -> Result<(), String> {
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn record_observation_batch<I>(
        &mut self,
        _circuit_id: &str,
        _module_span: Option<(&str, Span)>,
        _records: I,
    ) -> Result<(), String>
    where
        I: IntoIterator<Item = (ObservationPayload, ObservationRecord)>,
        I::IntoIter: ExactSizeIterator,
    {
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn record_effect_path(&mut self, _path: &str) {}

    #[inline(always)]
    #[cfg(test)]
    pub(crate) fn record_observe_record(&mut self) {}

    #[inline(always)]
    pub(crate) fn record_observe_boundary(&mut self) {}

    #[inline(always)]
    pub fn record_value(&mut self, _kind: &str, _name: &str, _value: &Value) {}

    #[inline(always)]
    pub(crate) fn record_semantic_op(
        &mut self,
        _op: &str,
        _query: &str,
        _round: usize,
        _rejected: bool,
    ) {
    }

    #[inline(always)]
    pub fn decision(&mut self, _decision: &str, _fields: &[(&str, String)]) {}

    #[inline(always)]
    pub fn modification(&mut self, _what: &str, _fields: &[(&str, String)]) {}

    #[inline(always)]
    pub fn run_start(&mut self, _project: &str, _version: &str) {}

    pub(crate) fn check(&mut self) -> Result<(), String> {
        Ok(())
    }

    pub(crate) fn finish(&mut self, _outcome: &str) -> Result<(), String> {
        Ok(())
    }
}

impl WriterState {
    fn write(&mut self, body: &str, live: bool, ts_millis: u64) {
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
        self.write_validated(body, live || oversized, terminal, ts_millis);
        if oversized && !self.sink_failed && !self.quota_exceeded {
            // The replacement gap line was appended and chained; queue exactly
            // one typed Gap projection for the owner to publish.
            self.recorded_event_gaps = self.recorded_event_gaps.saturating_add(1);
        }
    }

    /// Barrier-visible failure: only a dead sink or an exhausted quota stops
    /// the producer stream. The sticky oversized-event error is soft — the
    /// journal keeps appending — and is reported at `check`/`finish` when the
    /// writer state is joined back.
    fn hard_error(&self) -> Option<String> {
        if self.sink_failed || self.quota_exceeded {
            Some(
                self.write_error
                    .clone()
                    .unwrap_or_else(|| "run journal sink failed".to_string()),
            )
        } else {
            None
        }
    }

    #[inline(always)]
    fn write_static(&mut self, body: &str, ts_millis: u64) {
        if self.sink_failed || self.quota_exceeded {
            return;
        }
        self.write_validated(body, false, false, ts_millis);
    }

    fn write_observe_boundaries(&mut self, repeats: u16, ts_millis: u64) {
        if self.sink_failed || self.quota_exceeded || repeats == 0 {
            return;
        }
        let mut line = std::mem::take(&mut self.line_scratch);
        for _ in 0..repeats {
            self.write_validated_reusing(
                &mut line,
                WriterBody::ObservePath.as_str(),
                false,
                false,
                ts_millis,
            );
            if self.sink_failed || self.quota_exceeded {
                break;
            }
            self.write_validated_reusing(
                &mut line,
                WriterBody::ObserveRecord.as_str(),
                false,
                false,
                ts_millis,
            );
            if self.sink_failed || self.quota_exceeded {
                break;
            }
        }
        self.line_scratch = line;
    }

    fn write_validated(&mut self, body: &str, live: bool, terminal: bool, ts_millis: u64) {
        let mut line = std::mem::take(&mut self.line_scratch);
        self.write_validated_reusing(&mut line, body, live, terminal, ts_millis);
        self.line_scratch = line;
    }

    #[inline(always)]
    fn write_validated_reusing(
        &mut self,
        line: &mut String,
        body: &str,
        live: bool,
        terminal: bool,
        ts_millis: u64,
    ) {
        let next_seq = self.seq + 1;
        line.clear();
        line.reserve(body.len() + 190);
        // The envelope is fixed and overwhelmingly hot. Direct decimal append
        // avoids three generic formatter dispatches per event while preserving
        // the exact JSON bytes (`seconds.millis`, including leading zeroes).
        line.push_str("{\"seq\":");
        push_u64(line, next_seq);
        line.push_str(",\"ts\":");
        if self.cached_ts_millis != Some(ts_millis) {
            self.cached_ts_ascii.clear();
            push_u64(&mut self.cached_ts_ascii, ts_millis / 1000);
            self.cached_ts_ascii.push('.');
            push_millis(&mut self.cached_ts_ascii, ts_millis % 1000);
            self.cached_ts_millis = Some(ts_millis);
        }
        line.push_str(&self.cached_ts_ascii);
        line.push(',');
        line.push_str(body);
        // Tamper-evident chain: hash = sha256(prev_hash || line-so-far). Any
        // edit/removal breaks the chain from that point forward.
        let next_hash = journal_chain_hash_reuse(&self.prev_hash, line, &mut self.hash_scratch);
        let next_hash_hex = hash_hex_bytes(&next_hash);
        append_hash_fields(line, &self.prev_hash_hex, &next_hash_hex);
        line.push('}');
        let line_bytes = line.len() as u64 + 1;
        let limit = if terminal {
            self.max_bytes
        } else {
            self.max_bytes.saturating_sub(TERMINAL_RESERVE_BYTES)
        };
        if self.bytes_written.saturating_add(line_bytes) > limit {
            self.write_quota_gap(next_seq, ts_millis);
            return;
        }
        if self.append_line(line, live) {
            self.prev_hash = next_hash;
            self.prev_hash_hex = next_hash_hex;
        }
    }

    #[cold]
    fn write_quota_gap(&mut self, next_seq: u64, ts_millis: u64) {
        self.quota_exceeded = true;
        self.write_error.get_or_insert_with(|| {
            format!(
                "run journal exceeded the {} byte producer quota",
                self.max_bytes
            )
        });
        let mut gap = format!(
            "{{\"seq\":{next_seq},\"ts\":{}.{:03},\"kind\":\"journal.gap\",\"reason\":\"journal_quota_exceeded\",\"max_bytes\":{}",
            ts_millis / 1000,
            ts_millis % 1000,
            self.max_bytes
        );
        let gap_hash = journal_chain_hash(&self.prev_hash, &gap);
        let gap_hash_hex = hash_hex_bytes(&gap_hash);
        append_hash_fields(&mut gap, &self.prev_hash_hex, &gap_hash_hex);
        gap.push('}');
        if self.bytes_written + gap.len() as u64 + 1 <= self.max_bytes
            && self.append_line(&gap, true)
        {
            self.prev_hash = gap_hash;
            self.prev_hash_hex = gap_hash_hex;
        }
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

    #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
    fn maybe_start_drive_cache_checkpoint(&mut self) {
        #[cfg(test)]
        let threshold_bytes = self
            .drive_cache_checkpoint_hook
            .as_ref()
            .map_or(ASYNC_DRIVE_CACHE_CHECKPOINT_BYTES, |hook| {
                hook.threshold_bytes
            });
        #[cfg(not(test))]
        let threshold_bytes = ASYNC_DRIVE_CACHE_CHECKPOINT_BYTES;
        if self.bytes_written < threshold_bytes
            || self.drive_cache_checkpoint.is_some()
            || !self.flush_pending()
        {
            return;
        }
        let Some(file) = self.file.as_ref().and_then(|file| file.try_clone().ok()) else {
            return;
        };
        #[cfg(test)]
        let hook = self.drive_cache_checkpoint_hook.clone();
        #[cfg(test)]
        let checkpoint_hook = hook.clone();
        self.drive_cache_checkpoint = thread::Builder::new()
            .name("sema-journal-checkpoint".into())
            .spawn(move || {
                #[cfg(test)]
                if let Some(hook) = hook {
                    let _ = hook.started.send(());
                    let _ = hook.release.lock().unwrap().recv();
                    if hook.fail {
                        return Err(std::io::Error::other(
                            "injected drive-cache checkpoint failure",
                        ));
                    }
                }
                sync_file_to_drive_cache(&file)
            })
            .ok()
            .map(|handle| DriveCacheCheckpoint {
                handle: Some(handle),
                #[cfg(test)]
                hook: checkpoint_hook,
            });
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

fn run_writer(mut state: WriterState, receiver: Receiver<WriterCommand>) -> WriterState {
    let mut semantic_body = String::with_capacity(128);
    loop {
        match receiver.recv() {
            Ok(WriterCommand::Event {
                body,
                live,
                ts_millis,
            }) => {
                state.write(body.as_str(), live, ts_millis);
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                state.maybe_start_drive_cache_checkpoint();
            }
            Ok(WriterCommand::Batch(batch)) => {
                for event in batch.events {
                    match event.body {
                        BatchedWriterBody::Owned(index) => {
                            debug_assert_eq!(event.repeats, 1);
                            state.write(&batch.owned[index as usize], false, event.ts_millis)
                        }
                        BatchedWriterBody::SemanticOp {
                            op,
                            query,
                            round,
                            rejected,
                        } => {
                            debug_assert_eq!(event.repeats, 1);
                            append_semantic_op_body(
                                &mut semantic_body,
                                &batch.interned[op as usize],
                                &batch.interned[query as usize],
                                u64::from(round),
                                rejected,
                            );
                            state.write(&semantic_body, false, event.ts_millis)
                        }
                        BatchedWriterBody::ObserveBoundary => {
                            state.write_observe_boundaries(event.repeats, event.ts_millis);
                        }
                        BatchedWriterBody::ObservePath
                        | BatchedWriterBody::ObserveRecord
                        | BatchedWriterBody::ModelInvokePath
                        | BatchedWriterBody::ModelEmbedPath => {
                            debug_assert_eq!(event.repeats, 1);
                            state.write_static(event.body.as_str(&batch.owned), event.ts_millis)
                        }
                    }
                }
                #[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
                state.maybe_start_drive_cache_checkpoint();
            }
            Ok(WriterCommand::Barrier(response)) => {
                state.flush_pending();
                let _ = response.send(state.hard_error());
            }
            #[cfg(test)]
            Ok(WriterCommand::Panic) => panic!("injected asynchronous journal failure"),
            Ok(WriterCommand::Stop) => return state,
            Err(_) => {
                state.flush_pending();
                return state;
            }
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

#[cfg(not(feature = "no-journal"))]
impl Drop for Journal {
    fn drop(&mut self) {
        if !self.published {
            self.file.take();
            self.writer_lease.take();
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

fn record_needs_live_flush<T: AsRef<str>>(kind: &str, fields: &[(&str, T)]) -> bool {
    record_kind_needs_live_flush(kind)
        || fields.iter().any(|(name, value)| {
            let value = value.as_ref();
            *name == "error"
                || (*name == "op" && value == "observe.flush")
                || (*name == "status" && matches!(value, "denied" | "failed" | "unavailable"))
        })
}

#[cfg(not(feature = "no-journal"))]
struct RunPlacement {
    run_id: String,
    staging_dir: PathBuf,
    final_dir: PathBuf,
    runs_dir: PathBuf,
}

#[cfg(not(feature = "no-journal"))]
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

#[cfg(not(feature = "no-journal"))]
fn write_manifest(
    run_dir: &Path,
    run_id: &str,
    project: &str,
    started_at: f64,
    context: &RunContext,
    level: JournalLevel,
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
        format!("\"journal_level\":\"{}\"", level.label()),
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
    if let Some(parent_circuit_id) = &context.parent_circuit_id {
        fields.push(format!(
            "\"parent_circuit_id\":\"{}\"",
            json::escape(parent_circuit_id)
        ));
    }
    if let Some(parent_node_id) = &context.parent_node_id {
        fields.push(format!(
            "\"parent_node_id\":\"{}\"",
            json::escape(parent_node_id)
        ));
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
        .and_then(|_| full_sync_file(&file))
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
fn create_writer_lease(path: &Path) -> Result<File, String> {
    use std::os::fd::AsRawFd;

    let file = create_private_file(path, "run writer lease")?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Ok(file)
    } else {
        let error = std::io::Error::last_os_error();
        drop(file);
        let _ = fs::remove_file(path);
        Err(format!(
            "cannot lock run writer lease {}: {error}",
            path.display()
        ))
    }
}

#[cfg(not(unix))]
fn create_writer_lease(path: &Path) -> Result<File, String> {
    let _ = path;
    Err("run writer leases are unavailable on this platform".into())
}

#[cfg(not(feature = "no-journal"))]
fn sync_journal(file: &File, durable_commit_follows: bool) -> std::io::Result<()> {
    #[cfg(target_vendor = "apple")]
    if durable_commit_follows {
        // Run publication and completion both end in a separate full-sync plus
        // directory commit. A file fsync first moves journal bytes to the drive;
        // the following full durability point flushes that cache before the
        // atomic commit, avoiding a redundant whole-device flush for this file.
        if sync_file_to_drive_cache(file).is_ok() {
            return Ok(());
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    let _ = durable_commit_follows;
    full_sync_file(file)
}

#[cfg(all(target_vendor = "apple", not(feature = "no-journal")))]
fn sync_file_to_drive_cache(file: &File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;

    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn full_sync_file(file: &File) -> std::io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;

        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) } == 0 {
            return Ok(());
        }
        return Err(std::io::Error::last_os_error());
    }
    #[cfg(not(target_vendor = "apple"))]
    file.sync_all()
}

#[cfg(unix)]
fn sync_directory(path: &Path, label: &str) -> Result<(), String> {
    File::open(path)
        .and_then(|directory| full_sync_file(&directory))
        .map_err(|error| format!("cannot sync {label} {}: {error}", path.display()))
}

#[cfg(windows)]
fn sync_directory(_path: &Path, _label: &str) -> Result<(), String> {
    // Windows has no std API for a crash-durable directory entry, and a
    // BACKUP_SEMANTICS directory handle cannot be passed to FlushFileBuffers.
    // File bytes are fully synced and rename is atomic, but hosted Windows
    // qualification must retain this weaker namespace-durability scope.
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn sync_directory(_path: &Path, _label: &str) -> Result<(), String> {
    Err("directory durability is unsupported on this platform".to_string())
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
fn open_read_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new().read(true).custom_flags(0x100).open(path)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn open_read_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(0x20000)
        .open(path)
}

#[cfg(windows)]
fn open_read_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .read(true)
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
fn open_read_no_follow(_path: &Path) -> std::io::Result<File> {
    Err(std::io::Error::other(
        "no-follow file reads are unsupported on this platform",
    ))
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

#[cfg(windows)]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    matches!(
        (
            left.volume_serial_number(),
            left.file_index(),
            right.volume_serial_number(),
            right.file_index(),
        ),
        (Some(left_volume), Some(left_index), Some(right_volume), Some(right_index))
            if left_volume == right_volume && left_index == right_index
    )
}

#[cfg(not(any(unix, windows)))]
fn same_file_identity(_left: &Metadata, _right: &Metadata) -> bool {
    false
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
    if !same_file_identity(&open, &named) {
        return Err(format!("run journal path {} was replaced", path.display()));
    }
    Ok(())
}

fn verify_bound_completion(prepared: &PreparedCompletion, path: &Path) -> Result<(), String> {
    let retained = prepared
        .file
        .metadata()
        .map_err(|error| format!("cannot inspect retained run completion: {error}"))?;
    let named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect run completion {}: {error}", path.display()))?;
    if !retained.is_file()
        || named.file_type().is_symlink()
        || !named.is_file()
        || retained.len() != prepared.bytes
        || named.len() != prepared.bytes
        || !same_file_identity(&retained, &named)
    {
        return Err(format!(
            "run completion changed after it was staged: {}",
            path.display()
        ));
    }
    let (bytes, sha256) = digest_file(path, MAX_RUN_COMPLETION_BYTES, "run completion")?;
    let retained_after = prepared
        .file
        .metadata()
        .map_err(|error| format!("cannot re-inspect retained run completion: {error}"))?;
    let named_after = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot re-inspect run completion {}: {error}",
            path.display()
        )
    })?;
    if bytes != prepared.bytes
        || sha256 != prepared.sha256
        || named_after.file_type().is_symlink()
        || !named_after.is_file()
        || !same_file_identity(&retained, &retained_after)
        || !same_file_identity(&retained_after, &named_after)
    {
        return Err(format!(
            "run completion content or identity changed after it was staged: {}",
            path.display()
        ));
    }
    Ok(())
}

fn new_content_digest() -> ring::digest::Context {
    ring::digest::Context::new(&ring::digest::SHA256)
}

fn verify_content_digest(
    file: &File,
    path: &Path,
    expected: &ring::digest::Context,
    expected_bytes: u64,
) -> Result<u64, String> {
    let mut file = file
        .try_clone()
        .map_err(|error| format!("cannot clone run journal {}: {error}", path.display()))?;
    // Finalization has joined the sole writer and rejects every later append.
    // A duplicated Unix descriptor may share its cursor, but no subsequent
    // operation depends on that cursor (append writes were O_APPEND).
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("cannot rewind run journal {}: {error}", path.display()))?;
    let mut actual = new_content_digest();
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
        if bytes_read > expected_bytes {
            return Err(format!(
                "run journal grew during final readback: expected {expected_bytes} bytes, read at least {bytes_read}: {}",
                path.display()
            ));
        }
        actual.update(&buffer[..read]);
    }
    if bytes_read != expected_bytes {
        return Err(format!(
            "run journal length changed during final readback: expected {expected_bytes}, read {bytes_read}: {}",
            path.display()
        ));
    }
    if actual.finish().as_ref() != expected.clone().finish().as_ref() {
        return Err(format!(
            "run journal content changed while the run was active: {}",
            path.display()
        ));
    }
    verify_open_file(&file, path, expected_bytes)?;
    Ok(bytes_read)
}

#[cfg(not(feature = "no-journal"))]
fn sync_and_verify_content(
    file: &File,
    path: &Path,
    expected: &ring::digest::Context,
    expected_bytes: u64,
    fail_journal_sync: bool,
) -> FinalReadback {
    let sync_result = if fail_journal_sync {
        Err(std::io::Error::other("injected run journal sync failure"))
    } else {
        sync_journal(file, true)
    };
    if let Err(error) = sync_result {
        return FinalReadback::SyncFailed(format!(
            "cannot sync run journal {}: {error}",
            path.display()
        ));
    }
    if let Err(error) = verify_open_file(file, path, expected_bytes) {
        return FinalReadback::VerificationFailed(error);
    }
    match verify_content_digest(file, path, expected, expected_bytes) {
        Ok(bytes) => FinalReadback::Verified(bytes),
        Err(error) => FinalReadback::VerificationFailed(error),
    }
}

fn terminal_status(outcome: &str) -> Result<&'static str, String> {
    match outcome {
        "ok" => Ok("succeeded"),
        "cancelled" => Ok("cancelled"),
        "abandoned" => Ok("abandoned"),
        "session.unused" => Ok("unused"),
        "error" | "load.error" => Ok("failed"),
        value if value.starts_with("error: ") && value.len() > 7 => Ok("failed"),
        _ => Err(format!("unsupported terminal run outcome {outcome:?}")),
    }
}

fn digest_file(path: &Path, max_bytes: u64, label: &str) -> Result<(u64, String), String> {
    let named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if named.file_type().is_symlink() || !named.is_file() || named.len() > max_bytes {
        return Err(format!(
            "{label} must be a regular non-symlink file within the {max_bytes}-byte limit"
        ));
    }
    let mut file = open_read_no_follow(path)
        .map_err(|error| format!("cannot read {label} {}: {error}", path.display()))?;
    let opened = file
        .metadata()
        .map_err(|error| format!("cannot inspect opened {label} {}: {error}", path.display()))?;
    if !opened.is_file() || opened.len() > max_bytes || !same_file_identity(&named, &opened) {
        return Err(format!(
            "{label} changed while opening the named file: {}",
            path.display()
        ));
    }
    let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buffer = [0_u8; 64 * 1024];
    let mut bytes = 0_u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("cannot hash {label} {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        bytes = bytes
            .checked_add(read as u64)
            .ok_or_else(|| format!("{label} byte count overflowed"))?;
        if bytes > max_bytes {
            return Err(format!("{label} grew beyond the {max_bytes}-byte limit"));
        }
        digest.update(&buffer[..read]);
    }
    let final_named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot recheck {label} {}: {error}", path.display()))?;
    let final_opened = file
        .metadata()
        .map_err(|error| format!("cannot recheck opened {label} {}: {error}", path.display()))?;
    if final_named.file_type().is_symlink()
        || !final_named.is_file()
        || bytes != final_opened.len()
        || bytes != final_named.len()
        || !same_file_identity(&opened, &final_opened)
        || !same_file_identity(&final_named, &final_opened)
    {
        return Err(format!("{label} changed during digest: {}", path.display()));
    }
    Ok((bytes, hex_digest(digest.finish().as_ref())))
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

pub(crate) fn journal_chain_seed() -> [u8; 32] {
    Sha256::digest(JOURNAL_CHAIN_DOMAIN.as_bytes()).into()
}

pub(crate) fn journal_chain_hash(previous: &[u8; 32], line: &str) -> [u8; 32] {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    context.update(previous);
    context.update(line.as_bytes());
    context.finish().as_ref().try_into().unwrap()
}

pub(crate) fn journal_chain_hash_reuse(
    previous: &[u8; 32],
    line: &str,
    scratch: &mut Vec<u8>,
) -> [u8; 32] {
    scratch.clear();
    scratch.reserve(previous.len() + line.len());
    scratch.extend_from_slice(previous);
    scratch.extend_from_slice(line.as_bytes());
    ring::digest::digest(&ring::digest::SHA256, scratch)
        .as_ref()
        .try_into()
        .unwrap()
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

fn now_epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn intern_batched_text(values: &mut Vec<String>, text: &str) -> u16 {
    if let Some(index) = values.iter().position(|value| value == text) {
        return u16::try_from(index).expect("bounded semantic batch string index");
    }
    let index = u16::try_from(values.len()).expect("bounded semantic batch string index");
    values.push(text.to_string());
    index
}

fn append_semantic_op_body(output: &mut String, op: &str, query: &str, round: u64, rejected: bool) {
    output.clear();
    output.reserve(op.len() + query.len() + 80);
    output.push_str("\"kind\":\"semantic.op\",\"op\":\"");
    json::escape_into(output, op);
    output.push_str("\",\"query\":\"");
    json::escape_into(output, query);
    output.push_str("\",\"round\":\"");
    push_u64(output, round);
    output.push_str("\",\"status\":\"");
    output.push_str(if rejected { "repair" } else { "ok" });
    output.push('"');
}

fn push_u64(output: &mut String, mut value: u64) {
    let mut digits = [0; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    output.push_str(std::str::from_utf8(&digits[start..]).unwrap());
}

fn push_millis(output: &mut String, millis: u64) {
    debug_assert!(millis < 1000);
    output.push((b'0' + (millis / 100) as u8) as char);
    output.push((b'0' + ((millis / 10) % 10) as u8) as char);
    output.push((b'0' + (millis % 10) as u8) as char);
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

#[cfg(all(test, not(feature = "no-journal")))]
mod tests {
    use super::*;

    #[test]
    fn direct_decimal_envelope_format_matches_json_contract() {
        for value in [0, 1, 9, 10, 99, 100, 999, 1_000, u64::MAX] {
            let mut actual = String::new();
            push_u64(&mut actual, value);
            assert_eq!(actual, value.to_string());
        }
        for (millis, expected) in [
            (0, "000"),
            (1, "001"),
            (9, "009"),
            (10, "010"),
            (99, "099"),
            (100, "100"),
            (999, "999"),
        ] {
            let mut actual = String::new();
            push_millis(&mut actual, millis);
            assert_eq!(actual, expected);
        }
    }

    fn reference_observe_records(timestamps: &[u64]) -> String {
        let mut output = String::new();
        let mut previous = journal_chain_seed();
        let mut seq = 0;
        for timestamp in timestamps {
            for body in [
                "\"kind\":\"effect\",\"path\":\"observe.record\"",
                "\"kind\":\"effect\",\"op\":\"observe.record\"",
            ] {
                seq += 1;
                let mut line = format!(
                    "{{\"seq\":{seq},\"ts\":{}.{:03},{body}",
                    timestamp / 1000,
                    timestamp % 1000
                );
                let hash = journal_chain_hash(&previous, &line);
                append_hash_fields(
                    &mut line,
                    &hash_hex_bytes(&previous),
                    &hash_hex_bytes(&hash),
                );
                line.push_str("}\n");
                output.push_str(&line);
                previous = hash;
            }
        }
        output
    }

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
    fn verified_finalization_atomically_publishes_a_bound_completion_seal() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-completion-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        journal.run_start("test", "test");
        journal.record("observation", &[("value", "42".into())]);
        assert!(!run_dir.join(RUN_COMPLETION_PATH).exists());
        journal.finish("ok").unwrap();
        let completion = fs::read_to_string(run_dir.join(RUN_COMPLETION_PATH)).unwrap();
        assert!(completion.contains(&format!("\"schema\":\"{RUN_COMPLETION_SCHEMA}\"")));
        assert!(completion.contains("\"status\":\"succeeded\""));
        assert!(completion.contains("\"outcome\":\"ok\""));
        assert!(completion.contains(&format!("\"bytes\":{}", journal.bytes_written)));
        assert!(completion.contains(&format!("\"events\":{}", journal.seq)));
        assert!(!run_dir.join(".completion.tmp").exists());
        assert_eq!(
            journal.finalization_steps,
            [
                "journal_fsync",
                "verification",
                "completion_fullsync",
                "completion_rename",
                "directory_fullsync",
            ]
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(
                fs::metadata(run_dir.join(RUN_COMPLETION_PATH))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verifier_spawn_failure_uses_the_exact_serial_finalization_order() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-verifier-spawn-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        #[cfg(target_vendor = "apple")]
        let (checkpoint_started, checkpoint_joining, completion_sync_started) = {
            let (started, checkpoint_started) = sync_channel(1);
            let (release_checkpoint, release) = sync_channel(1);
            let (joining, checkpoint_joining) = sync_channel(1);
            let (completion_syncing, completion_sync_started) = sync_channel(1);
            journal.drive_cache_checkpoint_hook = Some(Arc::new(DriveCacheCheckpointTestHook {
                threshold_bytes: 1,
                started,
                release: Mutex::new(release),
                joining,
                completion_syncing,
                fail: true,
            }));
            release_checkpoint.send(()).unwrap();
            journal.enable_async().unwrap();
            (
                checkpoint_started,
                checkpoint_joining,
                completion_sync_started,
            )
        };
        journal.record("observation", &[("value", "42".into())]);
        journal.fail_verifier_spawn_once = true;
        journal.finish("ok").unwrap();
        #[cfg(target_vendor = "apple")]
        {
            let timeout = std::time::Duration::from_secs(5);
            checkpoint_started.recv_timeout(timeout).unwrap();
            checkpoint_joining.recv_timeout(timeout).unwrap();
            completion_sync_started.recv_timeout(timeout).unwrap();
            assert!(matches!(
                checkpoint_joining.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ));
        }
        assert_eq!(
            journal.finalization_steps,
            [
                "serial_sync_identity_digest",
                "serial_completion_stage",
                "completion_fullsync",
                "completion_rename",
                "directory_fullsync",
            ]
        );
        assert!(journal.final_dir.join(RUN_COMPLETION_PATH).is_file());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finalized_journal_closes_its_sink_and_rejects_all_later_writes() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-terminal-writer-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.record("observation", &[("value", "before".into())]);
        journal.finish("ok").unwrap();
        let bytes = fs::read(&journal.path).unwrap();
        let seq = journal.seq;

        assert!(journal.file.is_none());
        journal.record("observation", &[("value", "after".into())]);
        journal.run_start("test", "test");
        journal.run_end("error");
        assert_eq!(journal.seq, seq);
        assert_eq!(fs::read(&journal.path).unwrap(), bytes);
        let error = journal.check().unwrap_err();
        assert!(error.contains("journal.finalized"), "{error}");
        assert!(journal.enable_async().is_err());
        assert!(journal.finish("error").is_err());
        assert_eq!(fs::read(&journal.path).unwrap(), bytes);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_directory_sync_failure_rolls_back_and_syncs_the_removal() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-completion-sync-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.fail_completion_sync_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(error.contains("injected completed run directory sync failure"));
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.completion_cleanup_syncs, 1);
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert_eq!(
            journal.finalization_steps,
            [
                "journal_fsync",
                "verification",
                "completion_fullsync",
                "completion_rename",
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_commit_syncs_the_journal_without_publishing_a_completion() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-commit-sync-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.fail_journal_sync_once = true;
        journal.fail_completion_cleanup_sync_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(
            error.contains("injected run journal sync failure"),
            "{error}"
        );
        assert!(
            error.contains("injected unverified completion cleanup sync failure"),
            "{error}"
        );
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert!(journal.finalization_steps.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_file_sync_failure_keeps_the_run_unsealed() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-completion-file-sync-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.fail_completion_file_sync_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(
            error.contains("injected run completion file sync failure"),
            "{error}"
        );
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.completion_cleanup_syncs, 1);
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert_eq!(
            journal.finalization_steps,
            ["journal_fsync", "verification"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_persistence_and_temporary_removal_failures_are_compounded() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-completion-remove-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.fail_completion_file_sync_once = true;
        journal.fail_completion_temp_remove_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(
            error.contains("injected run completion file sync failure"),
            "{error}"
        );
        assert!(
            error.contains("injected temporary completion removal failure"),
            "{error}"
        );
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.completion_cleanup_syncs, 0);
        assert_eq!(journal.failed_commit_full_syncs, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_preparation_failure_keeps_the_run_unsealed() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-completion-preparation-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        fs::remove_file(journal.final_dir.join("manifest.json")).unwrap();
        let error = journal.finish("ok").unwrap_err();
        assert!(error.contains("cannot inspect run manifest"), "{error}");
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert_eq!(
            journal.finalization_steps,
            ["journal_fsync", "verification"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completion_rename_failure_removes_the_hidden_temporary() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-completion-rename-fault-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.fail_completion_rename_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(
            error.contains("injected run completion rename failure"),
            "{error}"
        );
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert_eq!(
            journal.finalization_steps,
            ["journal_fsync", "verification", "completion_fullsync"]
        );
        fs::remove_dir_all(root).unwrap();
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
        let mut reference = Sha256::new();
        reference.update(seed);
        reference.update(b"one");
        assert_eq!(a, <[u8; 32]>::from(reference.finalize()));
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
    fn reusable_chain_hash_matches_fixed_boundary_goldens() {
        let cases = [
            (
                String::new(),
                "6bad20c3ebc33b6b6eb4b84c279fffd10d5863ded910355a072d494dfcdc346f",
            ),
            (
                "canonical-small-line".to_string(),
                "876e659c45b7f4e395f79a962395470aef06d7b6ea788df9b294dee398dffdcc",
            ),
            (
                "z".repeat(MAX_EVENT_LINE_BYTES - 1),
                "fc57005fae99a8a5b65fb6d5d5ed35711ff3a6074d89530dd7024f00873d5327",
            ),
        ];
        let mut previous = journal_chain_seed();
        let mut scratch = Vec::new();
        for (line, golden) in cases {
            let reference = journal_chain_hash(&previous, &line);
            let reused = journal_chain_hash_reuse(&previous, &line, &mut scratch);
            assert_eq!(reused, reference);
            assert_eq!(hash_hex_bytes(&reused).as_slice(), golden.as_bytes());
            previous = reused;
        }
        assert_eq!(scratch.len(), MAX_EVENT_LINE_BYTES + 31);
    }

    #[test]
    fn streaming_content_digest_matches_portable_sha256() {
        let payload = (0..257_u16).flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let mut optimized = new_content_digest();
        let mut reference = Sha256::new();
        for chunk in payload.chunks(31) {
            optimized.update(chunk);
            reference.update(chunk);
        }
        assert_eq!(
            optimized.finish().as_ref(),
            <[u8; 32]>::from(reference.finalize())
        );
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
    fn specialized_effect_records_preserve_public_shape_and_chain() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-specialized-effects-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record_observe_boundary();
        journal.record_effect_path("model.invoke");
        journal.record_effect_path("model.embed");
        journal.record_semantic_op("rank\"op", "é".repeat(121).as_str(), 7, true);
        journal.check().unwrap();

        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 5);
        assert!(lines[0].contains("\"seq\":1,"));
        assert!(lines[0].contains("\"kind\":\"effect\",\"path\":\"observe.record\""));
        assert!(lines[1].contains("\"seq\":2,"));
        assert!(lines[1].contains("\"kind\":\"effect\",\"op\":\"observe.record\""));
        let first_timestamp = lines[0]
            .split_once(",\"kind\"")
            .unwrap()
            .0
            .split_once("\"ts\":")
            .unwrap()
            .1;
        let second_timestamp = lines[1]
            .split_once(",\"kind\"")
            .unwrap()
            .0
            .split_once("\"ts\":")
            .unwrap()
            .1;
        assert_eq!(first_timestamp, second_timestamp);
        assert!(lines[2].contains("\"seq\":3,"));
        assert!(lines[2].contains("\"kind\":\"effect\",\"path\":\"model.invoke\""));
        assert!(lines[3].contains("\"seq\":4,"));
        assert!(lines[3].contains("\"kind\":\"effect\",\"path\":\"model.embed\""));
        assert!(lines[4].contains("\"seq\":5,"));
        assert!(lines[4].contains(&format!(
            "\"kind\":\"semantic.op\",\"op\":\"rank\\\"op\",\"query\":\"{}\",\"round\":\"7\",\"status\":\"repair\"",
            "é".repeat(120)
        )));
        let mut previous = journal_chain_seed();
        for line in lines {
            let marker = line.find(",\"prev\":\"").unwrap();
            let actual = journal_chain_hash(&previous, &line[..marker]);
            let hash_marker = line.find(",\"hash\":\"").unwrap() + ",\"hash\":\"".len();
            assert_eq!(
                &line[hash_marker..hash_marker + 64],
                std::str::from_utf8(&hash_hex_bytes(&actual)).unwrap()
            );
            previous = actual;
        }
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn semantic_batches_preserve_exact_unicode_bytes_and_fallback_boundaries() {
        assert!(SEMANTIC_BATCH_TEXT_BYTES * ASYNC_BATCH_EVENTS * 2 <= MAX_EVENT_BODY_BYTES);
        let root = std::env::temp_dir().join(format!(
            "sema-journal-semantic-batch-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();

        let unicode_query = "é".repeat(121);
        let truncated_unicode = "é".repeat(120);
        assert!(journal.enqueue_semantic_op_at("rank\"op", &truncated_unicode, 7, true, 1_234,));
        journal.record_semantic_op("rank\"op", &unicode_query, 7, true);
        let oversized_op = format!("{}\"", "x".repeat(SEMANTIC_BATCH_TEXT_BYTES));
        journal.record_semantic_op(&oversized_op, "plain", 1, false);
        let wide_query = "🚀".repeat(121);
        journal.record_semantic_op("wide", &wide_query, 2, false);
        let oversized_round = usize::from(u16::MAX) + 1;
        journal.record_semantic_op("round", "plain", oversized_round, false);

        assert_eq!(journal.async_batch_events, 5);
        assert!(matches!(
            journal.async_batch[0].body,
            BatchedWriterBody::SemanticOp { .. }
        ));
        assert!(matches!(
            journal.async_batch[1].body,
            BatchedWriterBody::SemanticOp { .. }
        ));
        assert!(journal.async_batch[2..]
            .iter()
            .all(|event| matches!(event.body, BatchedWriterBody::Owned(_))));
        assert_eq!(journal.async_batch_interned.len(), 2);
        assert_eq!(journal.async_batch_owned.len(), 3);
        journal.check().unwrap();

        let expected = [
            format!(
                "\"kind\":\"semantic.op\",\"op\":\"rank\\\"op\",\"query\":\"{truncated_unicode}\",\"round\":\"7\",\"status\":\"repair\""
            ),
            format!(
                "\"kind\":\"semantic.op\",\"op\":\"rank\\\"op\",\"query\":\"{truncated_unicode}\",\"round\":\"7\",\"status\":\"repair\""
            ),
            format!(
                "\"kind\":\"semantic.op\",\"op\":\"{}\",\"query\":\"plain\",\"round\":\"1\",\"status\":\"ok\"",
                json::escape(&oversized_op)
            ),
            format!(
                "\"kind\":\"semantic.op\",\"op\":\"wide\",\"query\":\"{}\",\"round\":\"2\",\"status\":\"ok\"",
                "🚀".repeat(120)
            ),
            format!(
                "\"kind\":\"semantic.op\",\"op\":\"round\",\"query\":\"plain\",\"round\":\"{oversized_round}\",\"status\":\"ok\""
            ),
        ];
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), expected.len());
        assert!(lines[0].starts_with("{\"seq\":1,\"ts\":1.234,"));
        let mut previous = journal_chain_seed();
        for (line, expected_body) in lines.iter().zip(expected) {
            let body_start = line.find(",\"kind\":").unwrap() + 1;
            let body_end = line.find(",\"prev\":").unwrap();
            assert_eq!(&line[body_start..body_end], expected_body);
            let actual = journal_chain_hash(&previous, &line[..body_end]);
            let hash_start = line.find(",\"hash\":\"").unwrap() + ",\"hash\":\"".len();
            assert_eq!(
                &line[hash_start..hash_start + 64],
                std::str::from_utf8(&hash_hex_bytes(&actual)).unwrap()
            );
            previous = actual;
        }
        journal.ended = true;
        journal.stop_async();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_writer_preserves_fifo_lines_chain_and_bounded_queue() {
        assert!((ASYNC_QUEUE_EVENTS + 2) * MAX_EVENT_BODY_BYTES <= 8 * 1024 * 1024);
        let root =
            std::env::temp_dir().join(format!("sema-journal-async-fifo-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.set_level(JournalLevel::Minimal);
        journal.enable_async().unwrap();
        for index in 0..2_000 {
            journal.record_observe_boundary();
            journal.record_semantic_op("rank", "query", index, false);
        }
        journal.check().unwrap();
        assert!(journal.async_writer.is_some(), "check restarts the worker");

        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        let mut previous = journal_chain_seed();
        for (index, line) in lines.iter().enumerate() {
            assert!(line.starts_with(&format!("{{\"seq\":{},", index + 1)));
            let expected = match index % 3 {
                0 => "\"path\":\"observe.record\"",
                1 => "\"op\":\"observe.record\"",
                _ => "\"kind\":\"semantic.op\"",
            };
            assert!(line.contains(expected), "out-of-order event: {line}");
            if index % 3 == 2 {
                assert!(line.contains(&format!("\"round\":\"{}\"", index / 3)));
            }
            let marker = line.find(",\"prev\":\"").unwrap();
            let actual = journal_chain_hash(&previous, &line[..marker]);
            let hash_marker = line.find(",\"hash\":\"").unwrap() + ",\"hash\":\"".len();
            assert_eq!(
                &line[hash_marker..hash_marker + 64],
                std::str::from_utf8(&hash_hex_bytes(&actual)).unwrap()
            );
            previous = actual;
        }
        assert_eq!(lines.len(), 6_000);
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn observation_runs_preserve_exact_bytes_for_all_timestamp_transitions() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-observation-runs-{}",
            std::process::id()
        ));
        let timestamps = [1_234, 1_234, 1_234, 9_876, 1_234, u64::MAX, u64::MAX, 42];
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        for timestamp in timestamps {
            journal.enqueue_observe_boundary_at(timestamp);
        }
        assert_eq!(journal.async_batch_events, timestamps.len());
        assert_eq!(
            journal
                .async_batch
                .iter()
                .map(|event| event.repeats)
                .collect::<Vec<_>>(),
            [3, 1, 1, 2, 1]
        );
        journal.check().unwrap();
        let content = std::fs::read_to_string(&journal.path).unwrap();
        assert_eq!(content, reference_observe_records(&timestamps));
        journal.stop_async();
        assert_eq!(journal.seq, (timestamps.len() * 2) as u64);
        let mut previous = journal_chain_seed();
        for line in content.lines() {
            let marker = line.find(",\"prev\":\"").unwrap();
            previous = journal_chain_hash(&previous, &line[..marker]);
        }
        assert_eq!(journal.prev_hash, previous);
        journal.finish("ok").unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn observation_runs_keep_the_logical_batch_and_quota_boundaries() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-observation-bounds-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        for _ in 0..ASYNC_BATCH_EVENTS {
            journal.enqueue_observe_boundary_at(7);
        }
        assert!(journal.async_batch.is_empty());
        assert_eq!(journal.async_batch_events, 0);
        journal.enqueue_observe_boundary_at(7);
        assert_eq!(journal.async_batch[0].repeats, 1);
        journal.check().unwrap();
        assert_eq!(
            std::fs::read_to_string(&journal.path)
                .unwrap()
                .lines()
                .count(),
            (ASYNC_BATCH_EVENTS + 1) * 2
        );
        journal.finish("ok").unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        let quota_root = root.with_extension("quota");
        let timestamp = 12_345;
        let first_record_bytes = reference_observe_records(&[timestamp])
            .lines()
            .next()
            .unwrap()
            .len()
            + 1;
        let mut journal = Journal::new(&quota_root, "test", RunContext::default()).unwrap();
        journal.max_bytes = TERMINAL_RESERVE_BYTES + first_record_bytes as u64;
        journal.enable_async().unwrap();
        journal.enqueue_observe_boundary_at(timestamp);
        journal.enqueue_observe_boundary_at(timestamp);
        assert_eq!(journal.async_batch[0].repeats, 2);
        assert!(journal.check().unwrap_err().contains("producer quota"));
        let content = std::fs::read_to_string(&journal.path).unwrap();
        assert_eq!(content.lines().count(), 2);
        assert!(content
            .lines()
            .next()
            .unwrap()
            .contains("\"path\":\"observe.record\""));
        assert!(content
            .lines()
            .nth(1)
            .unwrap()
            .contains("journal_quota_exceeded"));
        let mut previous = journal_chain_seed();
        for line in content.lines() {
            let marker = line.find(",\"prev\":\"").unwrap();
            previous = journal_chain_hash(&previous, &line[..marker]);
        }
        assert_eq!(journal.prev_hash, previous);
        let frozen = (
            journal.seq,
            journal.bytes_written,
            journal.prev_hash,
            journal.prev_hash_hex,
            content,
        );
        journal.record_observe_boundary();
        assert!(journal.check().unwrap_err().contains("producer quota"));
        assert_eq!(
            (
                journal.seq,
                journal.bytes_written,
                journal.prev_hash,
                journal.prev_hash_hex,
                std::fs::read_to_string(&journal.path).unwrap(),
            ),
            frozen,
            "quota failure stays sticky without partial observation pairs"
        );
        journal.ended = true;
        journal.stop_async();
        std::fs::remove_dir_all(quota_root).unwrap();
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn apple_checkpoint_join_overlaps_only_completion_preparation() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-apple-checkpoint-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        let (started, checkpoint_started) = sync_channel(1);
        let (release_checkpoint, release) = sync_channel(1);
        let (joining, checkpoint_joining) = sync_channel(1);
        let (completion_syncing, completion_sync_started) = sync_channel(1);
        journal.drive_cache_checkpoint_hook = Some(Arc::new(DriveCacheCheckpointTestHook {
            threshold_bytes: 1,
            started,
            release: Mutex::new(release),
            joining,
            completion_syncing,
            fail: true,
        }));
        journal.enable_async().unwrap();
        journal.record_effect_path("model.invoke");
        let completion_temporary = journal.final_dir.join(".completion.tmp");
        let completion = journal.final_dir.join(RUN_COMPLETION_PATH);

        let (finished, finalization_finished) = sync_channel(1);
        let finalizer = thread::spawn(move || {
            let result = journal.finish("ok");
            let _ = finished.send(());
            (journal, result)
        });
        let timeout = std::time::Duration::from_secs(5);
        checkpoint_started.recv_timeout(timeout).unwrap();
        checkpoint_joining.recv_timeout(timeout).unwrap();
        let deadline = std::time::Instant::now() + timeout;
        while !completion_temporary.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(completion_temporary.is_file());
        assert!(!completion.exists());
        assert!(matches!(
            completion_sync_started.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        assert!(matches!(
            finalization_finished.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        release_checkpoint.send(()).unwrap();
        completion_sync_started.recv_timeout(timeout).unwrap();

        let (journal, result) = finalizer.join().unwrap();
        result.unwrap();
        finalization_finished.recv_timeout(timeout).unwrap();
        assert!(matches!(
            checkpoint_joining.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        assert_eq!(
            journal.finalization_steps,
            [
                "journal_fsync",
                "verification",
                "completion_fullsync",
                "completion_rename",
                "directory_fullsync",
            ]
        );
        assert!(journal.final_dir.join(RUN_COMPLETION_PATH).is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_owned_batches_preflight_the_byte_cap() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-async-owned-cap-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        let payload = "x".repeat(MAX_EVENT_BODY_BYTES / 2);
        let first = format!("\"kind\":\"first\",\"value\":\"{payload}\"");
        let second = format!("\"kind\":\"second\",\"value\":\"{payload}\"");
        assert!(
            first.len() < MAX_EVENT_BODY_BYTES && first.len() + second.len() > MAX_EVENT_BODY_BYTES
        );
        journal.enqueue(WriterBody::Owned(first), false);
        journal.enqueue(WriterBody::Owned(second.clone()), false);
        assert_eq!(journal.async_batch.len(), 1);
        assert_eq!(journal.async_batch_body_bytes, second.len());
        journal.check().unwrap();
        assert_eq!(
            std::fs::read_to_string(&journal.path)
                .unwrap()
                .lines()
                .count(),
            2
        );
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_live_barrier_flushes_prior_events() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-async-live-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        journal.record("observation", &[("value", "queued".into())]);
        journal.record_effect_path("model.invoke");
        journal.record_semantic_op("rank", "query", 1, false);
        journal.decision("policy", &[("outcome", "allowed".into())]);

        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("\"kind\":\"observation\""));
        assert!(lines[1].contains("\"path\":\"model.invoke\""));
        assert!(lines[2].contains("\"kind\":\"semantic.op\""));
        assert!(lines[3].contains("\"kind\":\"decision\""));
        assert!(journal.async_writer.is_some());
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn typed_observation_batch_is_atomic_ordered_and_uses_one_live_barrier() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-observation-batch-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        let node = crate::observation::stable_id("gate", &["batch"]);
        let before = journal.async_barriers;
        journal
            .record_observations(
                "circuit-test",
                None,
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: node.clone(),
                            node_kind: "gate",
                            title: "require gate".into(),
                            parent_id: None,
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Gate {
                            node_id: node.clone(),
                            outcome: "passed".into(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: node.clone(),
                            status: "complete",
                            reason: String::new(),
                        },
                    ),
                ],
            )
            .unwrap();
        assert_eq!(journal.observation_cursor, 3);
        assert_eq!(journal.async_barriers, before + 1);
        assert_eq!(journal.async_batch_events, 0);
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let observations = content.lines().collect::<Vec<_>>();
        assert_eq!(observations.len(), 1);
        assert!(observations[0].contains("\"kind\":\"observation.batch\""));
        for cursor in 1..=3 {
            assert!(observations[0].contains(&format!("\"cursor\":{cursor}")));
        }
        let node_offset = observations[0].find("\"type\":\"node\"").unwrap();
        let gate_offset = observations[0].find("\"type\":\"gate\"").unwrap();
        let status_offset = observations[0].find("\"type\":\"status\"").unwrap();
        assert!(node_offset < gate_offset && gate_offset < status_offset);
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();

        let root = std::env::temp_dir().join(format!(
            "sema-journal-observation-batch-invalid-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        let error = journal
            .record_observations(
                "circuit-test",
                None,
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Gate {
                            node_id: node.clone(),
                            outcome: "passed".into(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Gate {
                            node_id: node,
                            outcome: "unbounded-unknown".into(),
                        },
                    ),
                ],
            )
            .unwrap_err();
        assert!(error.contains("gate outcome"), "{error}");
        assert_eq!(journal.observation_cursor, 0);
        assert_eq!(journal.async_barriers, 0);
        assert_eq!(std::fs::read_to_string(&journal.path).unwrap(), "");
        journal.finish("error").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn passed_gate_records(node: &str) -> [(ObservationPayload, ObservationRecord); 2] {
        [
            (
                ObservationPayload::None,
                ObservationRecord::Node {
                    node_id: node.to_string(),
                    node_kind: "gate",
                    title: "require gate".into(),
                    parent_id: None,
                    role: None,
                    attempt: 1,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Gate {
                    node_id: node.to_string(),
                    outcome: "passed".into(),
                },
            ),
        ]
    }

    #[test]
    fn oversized_event_projects_one_typed_gap_on_the_next_observation_write() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-gap-producer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record(
            "too.large",
            &[("payload", "x".repeat(MAX_EVENT_BODY_BYTES))],
        );
        assert_eq!(journal.pending_gap_observations, 1);
        let node = crate::observation::stable_id("gate", &["after-gap"]);
        journal
            .record_observations("circuit-test", None, passed_gate_records(&node))
            .unwrap();
        assert_eq!(journal.pending_gap_observations, 0);
        assert_eq!(journal.observation_cursor, 3);
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(
            lines.len(),
            3,
            "raw gap, typed gap, then the producer batch"
        );
        assert!(lines[0].contains("\"kind\":\"journal.gap\""));
        assert!(lines[1].contains("\"kind\":\"observation\","));
        assert!(lines[1].contains("\"type\":\"gap\""));
        assert!(lines[1].contains("\"reason\":\"event_too_large\""));
        assert!(lines[1].contains("\"lost_records\":1"));
        assert!(lines[1].contains("\"cursor\":1"));
        assert!(lines[2].contains("\"kind\":\"observation.batch\""));
        assert!(lines[2].contains("\"cursor\":2") && lines[2].contains("\"cursor\":3"));
        // The run still fails loudly at the health check even though the
        // typed stream continued past the replaced event.
        assert!(journal.check().unwrap_err().contains("event exceeded"));
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn typed_gap_flush_works_under_the_asynchronous_writer() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-gap-async-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        journal.record(
            "too.large",
            &[("payload", "x".repeat(MAX_EVENT_BODY_BYTES))],
        );
        journal.record(
            "too.large.again",
            &[("payload", "y".repeat(MAX_EVENT_BODY_BYTES))],
        );
        assert_eq!(journal.pending_gap_observations, 2);
        let node = crate::observation::stable_id("gate", &["async-after-gap"]);
        journal
            .record_observations("circuit-test", None, passed_gate_records(&node))
            .unwrap();
        assert_eq!(journal.pending_gap_observations, 0);
        assert!(
            journal.async_writer.is_some(),
            "soft gap must not stop async"
        );
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let typed_gap = content
            .lines()
            .find(|line| line.contains("\"type\":\"gap\""))
            .expect("typed gap observation");
        assert!(typed_gap.contains("\"lost_records\":2"));
        assert!(typed_gap.contains("\"cursor\":1"));
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_typed_gap_flushes_at_run_end_without_further_producer_writes() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-gap-run-end-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record(
            "too.large",
            &[("payload", "x".repeat(MAX_EVENT_BODY_BYTES))],
        );
        assert_eq!(journal.pending_gap_observations, 1);
        journal.run_end("error");
        assert_eq!(journal.pending_gap_observations, 0);
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert!(lines[lines.len() - 2].contains("\"type\":\"gap\""));
        assert!(lines[lines.len() - 1].contains("\"kind\":\"run.end\""));
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn quota_gap_is_terminal_and_never_projects_a_typed_record() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-gap-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record("first", &[("payload", "start".into())]);
        journal.max_bytes = journal.bytes_written + TERMINAL_RESERVE_BYTES + 100;
        journal.record("filler", &[("payload", "z".repeat(512))]);
        assert!(journal.quota_exceeded, "quota gap must have fired");
        assert_eq!(
            journal.pending_gap_observations, 0,
            "quota gaps are terminal: no later write can carry a typed Gap"
        );
        let node = crate::observation::stable_id("gate", &["quota"]);
        let error = journal
            .record_observations("circuit-test", None, passed_gate_records(&node))
            .unwrap_err();
        assert!(error.contains("producer quota"), "{error}");
        let content = std::fs::read_to_string(&journal.path).unwrap();
        assert!(content.contains("journal_quota_exceeded"));
        assert!(!content.contains("\"type\":\"gap\""));
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn observed_child_context_stamps_manifest_and_observation_events() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-child-linkage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let parent_node = crate::observation::stable_id("agent", &["member-3"]);
        let mut journal = Journal::new(
            &root,
            "test",
            RunContext::child_observed("run-parent", "track-9", "circuit-parent", &parent_node),
        )
        .unwrap();
        let manifest =
            std::fs::read_to_string(journal.path.parent().unwrap().join("manifest.json")).unwrap();
        assert!(manifest.contains("\"parent_run_id\":\"run-parent\""));
        assert!(manifest.contains("\"track_id\":\"track-9\""));
        assert!(manifest.contains("\"parent_circuit_id\":\"circuit-parent\""));
        assert!(manifest.contains(&format!("\"parent_node_id\":\"{parent_node}\"")));
        let node = crate::observation::stable_id("gate", &["child"]);
        journal
            .record_observations("circuit-child", None, passed_gate_records(&node))
            .unwrap();
        journal.record("plain", &[("payload", "unstamped".into())]);
        journal.check().unwrap();
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let observation_line = content
            .lines()
            .find(|line| line.contains("\"kind\":\"observation.batch\""))
            .expect("observation event");
        assert!(observation_line.contains("\"parent_run_id\":\"run-parent\""));
        assert!(observation_line.contains("\"parent_circuit_id\":\"circuit-parent\""));
        assert!(observation_line.contains(&format!("\"parent_node_id\":\"{parent_node}\"")));
        let plain_line = content
            .lines()
            .find(|line| line.contains("\"kind\":\"plain\""))
            .expect("plain event");
        assert!(
            !plain_line.contains("parent_node_id"),
            "linkage stamps observation events only"
        );
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plain_child_context_never_invents_partial_linkage() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-child-plain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal =
            Journal::new(&root, "test", RunContext::child("run-parent", "track-9")).unwrap();
        let manifest =
            std::fs::read_to_string(journal.path.parent().unwrap().join("manifest.json")).unwrap();
        assert!(manifest.contains("\"parent_run_id\":\"run-parent\""));
        assert!(!manifest.contains("parent_circuit_id"));
        assert!(!manifest.contains("parent_node_id"));
        let node = crate::observation::stable_id("gate", &["plain-child"]);
        journal
            .record_observations("circuit-child", None, passed_gate_records(&node))
            .unwrap();
        let content = std::fs::read_to_string(&journal.path).unwrap();
        assert!(!content.contains("parent_node_id"));
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn runtime_width_observation_batch_is_one_event_and_fails_closed_on_overflow() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-observation-batch-dyn-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        let member = crate::observation::stable_id("agent", &["dyn-member"]);
        let dependency = crate::observation::stable_id("agent", &["dyn-dependency"]);
        let records = vec![
            (
                ObservationPayload::None,
                ObservationRecord::Node {
                    node_id: dependency.clone(),
                    node_kind: "agent",
                    title: "stage one".into(),
                    parent_id: None,
                    role: None,
                    attempt: 1,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Node {
                    node_id: member.clone(),
                    node_kind: "agent",
                    title: "stage two".into(),
                    parent_id: None,
                    role: None,
                    attempt: 2,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Edge {
                    from: dependency,
                    to: member.clone(),
                    edge_kind: "dependency",
                },
            ),
        ];
        journal
            .record_observation_batch("circuit-test", None, records)
            .unwrap();
        assert_eq!(journal.observation_cursor, 3);
        journal
            .record_observation_batch(
                "circuit-test",
                None,
                vec![(
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: member.clone(),
                        status: "running",
                        reason: String::new(),
                    },
                )],
            )
            .unwrap();
        assert_eq!(journal.observation_cursor, 4);
        let content = std::fs::read_to_string(&journal.path).unwrap();
        let lines = content.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"kind\":\"observation.batch\""));
        assert!(lines[0].contains("\"edge_kind\":\"dependency\""));
        assert!(
            lines[1].contains("\"kind\":\"observation\","),
            "width-1 dynamic batches keep single-observation event parity"
        );
        let error = journal
            .record_observation_batch(
                "circuit-test",
                None,
                vec![
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: member,
                            status: "running",
                            reason: String::new(),
                        },
                    );
                    MAX_OBSERVATION_BATCH_RECORDS + 1
                ],
            )
            .unwrap_err();
        assert!(error.contains("record limit"), "{error}");
        assert_eq!(journal.observation_cursor, 4);
        assert_eq!(
            std::fs::read_to_string(&journal.path)
                .unwrap()
                .lines()
                .count(),
            2,
            "an oversized batch publishes nothing"
        );
        journal.finish("ok").unwrap();
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_sink_failure_is_sticky_and_loud() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-async-sink-failure-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.file = Some(File::open(&journal.path).unwrap());
        journal.enable_async().unwrap();
        let node = crate::observation::stable_id("agent", &["sink-failure"]);
        let error = journal
            .record_observations(
                "circuit-test",
                None,
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: node.clone(),
                            node_kind: "agent",
                            title: "sink failure".into(),
                            parent_id: None,
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: node,
                            status: "complete",
                            reason: String::new(),
                        },
                    ),
                ],
            )
            .unwrap_err();
        assert!(error.contains("cannot append run journal"), "{error}");
        assert!(journal.async_writer.is_none());
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_worker_panic_is_reported_without_restart() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-async-panic-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.enable_async().unwrap();
        journal.panic_async_writer();
        let error = journal.check().unwrap_err();
        assert!(error.contains("worker panicked"), "{error}");
        assert!(journal.async_writer.is_none());
        journal.ended = true;
        drop(journal);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn asynchronous_drop_joins_and_writes_terminal_event() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-async-drop-{}", std::process::id()));
        let path = {
            let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
            journal.enable_async().unwrap();
            for _ in 0..500 {
                journal.record_observe_record();
            }
            journal.path.clone()
        };
        let content = std::fs::read_to_string(path).unwrap();
        assert_eq!(content.lines().count(), 501);
        assert!(content.contains("\"kind\":\"run.end\""));
        assert!(content.contains("\"events\":500"));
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
        journal.enable_async().unwrap();
        journal.record_observe_boundary();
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
        journal.fail_completion_cleanup_sync_once = true;
        let error = journal.finish("ok").unwrap_err();
        assert!(
            error.contains("content changed while the run was active"),
            "{error}"
        );
        assert!(
            error.contains("injected unverified completion cleanup sync failure"),
            "{error}"
        );
        assert!(!journal
            .path
            .parent()
            .unwrap()
            .join(RUN_COMPLETION_PATH)
            .exists());
        assert!(!journal
            .path
            .parent()
            .unwrap()
            .join(".completion.tmp")
            .exists());
        assert_eq!(journal.failed_commit_full_syncs, 1);
        assert_eq!(journal.finalization_steps, ["journal_fsync"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn final_readback_rejects_growth_beyond_the_producer_bound() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-content-growth-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record("stable", &[("payload", "bounded".into())]);
        journal.check().unwrap();
        let expected = journal.content_digest.clone();
        let expected_bytes = journal.bytes_written;
        let mut second = OpenOptions::new().append(true).open(&journal.path).unwrap();
        second.write_all(b"x").unwrap();
        second.flush().unwrap();
        let error = verify_content_digest(
            journal.file.as_ref().unwrap(),
            &journal.path,
            &expected,
            expected_bytes,
        )
        .unwrap_err();
        assert!(error.contains("grew during final readback"), "{error}");
        journal.ended = true;
        journal.finalized = true;
        fs::remove_dir_all(root).unwrap();
    }

    fn prepared_completion(label: &str) -> (PathBuf, Journal, PreparedCompletion) {
        let root =
            std::env::temp_dir().join(format!("sema-journal-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.run_end("ok");
        journal.check_with(true).unwrap();
        let staged = journal
            .stage_completion("ok", journal.bytes_written)
            .unwrap();
        let prepared = journal.sync_staged_completion(staged).unwrap();
        (root, journal, prepared)
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn completion_publish_rejects_same_length_temporary_replacement() {
        let (root, mut journal, prepared) = prepared_completion("completion-temp-replacement");
        let displaced = journal.final_dir.join("completion.displaced");
        fs::rename(&prepared.temporary, &displaced).unwrap();
        fs::write(&prepared.temporary, vec![b'x'; prepared.bytes as usize]).unwrap();

        let error = journal.publish_completion(prepared).unwrap_err();
        assert!(error.contains("changed after it was staged"), "{error}");
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn completion_publish_rejects_temporary_symlink_replacement() {
        use std::os::unix::fs::symlink;

        let (root, mut journal, prepared) = prepared_completion("completion-temp-symlink");
        let displaced = journal.final_dir.join("completion.displaced");
        fs::rename(&prepared.temporary, &displaced).unwrap();
        symlink(&displaced, &prepared.temporary).unwrap();

        let error = journal.publish_completion(prepared).unwrap_err();
        assert!(error.contains("changed after it was staged"), "{error}");
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn completion_commit_rejects_post_rename_same_length_mutation() {
        let (root, journal, prepared) = prepared_completion("completion-post-rename-mutation");
        fs::rename(&prepared.temporary, &prepared.final_path).unwrap();
        let mut bytes = fs::read(&prepared.final_path).unwrap();
        bytes[0] ^= 1;
        fs::write(&prepared.final_path, bytes).unwrap();

        let error = journal
            .verify_and_sync_published_completion(&prepared)
            .unwrap_err();
        assert!(
            error.contains("content or identity changed after it was staged"),
            "{error}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn completion_publish_rejects_a_same_length_named_file_replacement() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-content-replacement-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.run_start("test", "test");
        journal.run_end("ok");
        journal.check_with(true).unwrap();
        let bytes = fs::read(&journal.path).unwrap();
        let staged = journal
            .stage_completion("ok", journal.bytes_written)
            .unwrap();
        let prepared = journal.sync_staged_completion(staged).unwrap();
        let displaced = journal.final_dir.join("journal.displaced");
        fs::rename(&journal.path, &displaced).unwrap();
        fs::write(&journal.path, bytes).unwrap();
        let error = journal.publish_completion(prepared).unwrap_err();
        assert!(error.contains("was replaced"), "{error}");
        assert!(!journal.final_dir.join(RUN_COMPLETION_PATH).exists());
        assert!(!journal.final_dir.join(".completion.tmp").exists());
        journal.ended = true;
        journal.finalized = true;
        fs::remove_dir_all(root).unwrap();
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
