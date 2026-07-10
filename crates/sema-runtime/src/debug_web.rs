//! Loopback-only, read-only web inspector for one Sema run directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::debug_snapshot::{
    patch_lineage_digest, source_set_digest, stable_source_id, PatchMode, BASE_AST_REASON,
    EFFECTIVE_AST_MUTABLE_REASON, EFFECTIVE_AST_OVERLAY_REASON, EFFECTIVE_AST_STABLE_REASON,
    EXECUTION_PROVENANCE_SCHEMA, MAX_DECLARATIONS_PER_SOURCE, MAX_DECLARATION_NAME_CHARS,
    MAX_EXECUTION_PROVENANCE_BYTES, MAX_MODULE_ID_CHARS, MAX_PATCH_LINEAGE_IDS,
    MAX_PATCH_LINEAGE_ID_CHARS, MAX_PROVENANCE_PATCH_ID_BYTES, MAX_PROVENANCE_STDLIB_LABEL_BYTES,
    MAX_SNAPSHOT_DECLARATIONS, MAX_SNAPSHOT_SOURCES, MAX_SNAPSHOT_SOURCE_BYTES,
    MAX_SNAPSHOT_TOTAL_BYTES, MAX_SOURCE_INDEX_BYTES, PARSER_VERSION_REASON,
    PATCH_LINEAGE_DIGEST_DOMAIN, PATCH_LIVE_REASON, PATCH_PERSISTENT_REASON, PATCH_STAGED_REASON,
    SOURCE_ID_PREFIX, SOURCE_INDEX_PATH, SOURCE_SET_DIGEST_DOMAIN, SOURCE_SNAPSHOT_SCHEMA,
};
use crate::journal::{
    journal_chain_hash, journal_chain_seed, JOURNAL_CHAIN_DOMAIN, JOURNAL_INTEGRITY_SCHEMA,
    MAX_EVENT_LINE_BYTES,
};
use crate::json;
use crate::value::Value;

const INDEX_HTML: &str = include_str!("../../../debug-ui/index.html");
const APP_JS: &str = include_str!("../../../debug-ui/dist/app.js");
const STYLES_CSS: &str = include_str!("../../../debug-ui/styles.css");
const MANIFEST_SCHEMA: &str = "sema.run-manifest/v1";
const EVENT_SCHEMA: &str = "sema.journal-event/v0";
const API_SCHEMA: &str = "sema.debug.events/v1";
const SOURCE_API_SCHEMA: &str = "sema.debug.source/v1";
/// `patch:` prefix plus the maximum patch lineage id length.
const MAX_ORIGIN_CHARS: usize = 6 + MAX_PATCH_LINEAGE_ID_CHARS;
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_REQUEST_LINE: usize = 4 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_JOURNAL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SCAN_BYTES: usize = 64 * 1024 * 1024;
const CHECKPOINT_STRIDE_BYTES: u64 = 1024 * 1024;
const MAX_CHECKPOINTS: usize = (MAX_JOURNAL_BYTES / CHECKPOINT_STRIDE_BYTES) as usize + 2;
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PAGE_EVENTS: usize = 1_000;
const MAX_SOURCE_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_JSON_DEPTH: usize = 64;
const MAX_CONNECTIONS: usize = 8;
const MAX_SAFE_JSON_INT: i64 = 9_007_199_254_740_991;
const MAX_JAVASCRIPT_EPOCH_SECONDS: f64 = 8_640_000_000_000.0;

/// Serve a validated run journal without executing Sema code. Apart from OS
/// entropy for attach authorization, only the run's fixed files are read.
pub fn serve_debug_run(run_dir: &Path, port: u16) -> Result<(), String> {
    let server = DebugServer::bind(run_dir, port)?;
    eprintln!("[sema] read-only run inspector: {}", server.url());
    server.serve()
}

/// `sema debug run <project> [--port N]` (§W1): load and execute the project
/// while a loopback-only, token-protected, read-only inspector serves its live
/// run directory. The listener binds immediately after the run directory is
/// published — before module top-level statements execute — so the whole
/// observable program is streamable; after `main()` finishes the same server
/// keeps serving the completed run post-mortem until the process is
/// interrupted. The service reuses the exact `sema debug serve` machinery:
/// same token, Host/Origin checks, path confinement, and payload caps.
pub fn debug_run_project(project_dir: &Path, port: u16) -> Result<(), String> {
    let worker_slot: Arc<Mutex<Option<thread::JoinHandle<Result<(), String>>>>> =
        Arc::new(Mutex::new(None));
    let hook_slot = Arc::clone(&worker_slot);
    let interp = crate::interp::Interp::load_with_publish_hook(
        project_dir,
        Box::new(move |run_dir: &Path| {
            let server = DebugServer::bind(run_dir, port)?;
            eprintln!("[sema] live run inspector: {}", server.url());
            // Accepting starts here — before module top-level statements run —
            // so the complete observable program is live-streamable.
            let worker = thread::Builder::new()
                .name("sema-debug-serve".into())
                .spawn(move || server.serve())
                .map_err(|error| format!("cannot start debug run inspector thread: {error}"))?;
            *hook_slot
                .lock()
                .map_err(|_| "debug run inspector slot is poisoned".to_string())? = Some(worker);
            Ok(())
        }),
    )?;
    let worker = worker_slot
        .lock()
        .map_err(|_| "debug run inspector slot is poisoned".to_string())?
        .take()
        .ok_or_else(|| "debug run inspector was never started".to_string())?;
    let outcome = crate::loader::run_loaded_project(interp)?;
    eprintln!(
        "\n[sema] {} completed; journal at {}",
        outcome.project,
        outcome.journal_path.display()
    );
    eprintln!("[sema] inspector still serving; press Ctrl-C to stop");
    match worker.join() {
        Ok(result) => result,
        Err(_) => Err("debug run inspector thread panicked".into()),
    }
}

/// A bound, token-protected loopback inspector that has not started accepting
/// yet — the seam shared by `debug serve` (post-mortem) and `debug run`
/// (live), so both expose one identical read-only surface.
struct DebugServer {
    run: Arc<DebugRun>,
    attach_token: Arc<String>,
    listener: TcpListener,
    address: std::net::SocketAddr,
}

impl DebugServer {
    fn bind(run_dir: &Path, port: u16) -> Result<DebugServer, String> {
        let run = Arc::new(DebugRun::open(run_dir)?);
        let attach_token = Arc::new(new_attach_token()?);
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|error| format!("cannot bind Sema debug server: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot inspect Sema debug listener: {error}"))?;
        Ok(DebugServer {
            run,
            attach_token,
            listener,
            address,
        })
    }

    fn url(&self) -> String {
        format!("http://{}/{}/", self.address, self.attach_token)
    }

    fn serve(self) -> Result<(), String> {
        let active = Arc::new(AtomicUsize::new(0));
        for connection in self.listener.incoming() {
            match connection {
                Ok(mut stream) => {
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        active.fetch_sub(1, Ordering::AcqRel);
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                        let _ = write_response(
                            &mut stream,
                            &Response::error(503, "Service Unavailable", "debug server is busy"),
                            false,
                        );
                        continue;
                    }
                    let worker_run = Arc::clone(&self.run);
                    let worker_token = Arc::clone(&self.attach_token);
                    let worker_active = Arc::clone(&active);
                    let port = self.address.port();
                    if let Err(error) =
                        thread::Builder::new()
                            .name("sema-debug-http".into())
                            .spawn(move || {
                                let _guard = ActiveConnection(worker_active);
                                if let Err(error) = serve_connection(
                                    &worker_run,
                                    &mut stream,
                                    port,
                                    &worker_token,
                                ) {
                                    eprintln!("[sema] debug connection failed: {error}");
                                }
                            })
                    {
                        active.fetch_sub(1, Ordering::AcqRel);
                        eprintln!("[sema] cannot start debug connection worker: {error}");
                    }
                }
                Err(error) => eprintln!("[sema] debug accept failed: {error}"),
            }
        }
        Ok(())
    }
}

pub fn latest_debug_run(project_root: &Path) -> Result<PathBuf, String> {
    let project_root = fs::canonicalize(project_root)
        .map_err(|error| format!("cannot resolve project root: {error}"))?;
    let sema = project_root.join(".sema");
    require_real_directory(&sema, "Sema state directory")?;
    let runs = sema.join("runs");
    require_real_directory(&runs, "run store")?;
    let resolved_runs = fs::canonicalize(&runs)
        .map_err(|error| format!("cannot resolve run store {}: {error}", runs.display()))?;
    if resolved_runs != runs || !resolved_runs.starts_with(&project_root) {
        return Err(format!(
            "run store escapes the project root: {}",
            resolved_runs.display()
        ));
    }
    let entries = fs::read_dir(&runs)
        .map_err(|error| format!("cannot read run store {}: {error}", runs.display()))?;
    let mut latest = None;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot inspect run store entry: {error}"))?;
        let path = entry.path();
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| name.starts_with(".staging-")) {
            // A producer only publishes `run-*` via an atomic rename after every
            // artifact is synced. Staging entries are incomplete by definition,
            // including leftovers from a terminated older process.
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect run candidate {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "run store entry must not be a symlink: {}",
                path.display()
            ));
        }
        let run_named = name.is_some_and(|name| name.starts_with("run-"));
        if !metadata.is_dir() {
            if run_named {
                return Err(format!(
                    "run candidate must be a real directory: {}",
                    path.display()
                ));
            }
            continue;
        }
        let resolved = fs::canonicalize(&path)
            .map_err(|error| format!("cannot resolve run candidate {}: {error}", path.display()))?;
        if resolved.parent() != Some(resolved_runs.as_path()) {
            return Err(format!(
                "run candidate escapes the run store: {}",
                resolved.display()
            ));
        }
        if !validate_run_artifacts(&resolved)? {
            continue;
        }
        if latest
            .as_ref()
            .is_none_or(|prior: &PathBuf| resolved.file_name() > prior.file_name())
        {
            latest = Some(resolved);
        }
    }
    latest.ok_or_else(|| format!("no interpreter runs found under {}", runs.display()))
}

fn require_real_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "{label} must be a real directory inside the project: {}",
            path.display()
        ));
    }
    Ok(())
}

fn validate_run_artifacts(run_dir: &Path) -> Result<bool, String> {
    let manifest = run_dir.join("manifest.json");
    let journal = run_dir.join("journal.jsonl");
    let manifest_metadata = fs::symlink_metadata(&manifest);
    let journal_metadata = fs::symlink_metadata(&journal);
    if manifest_metadata
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        || journal_metadata
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(false);
    }
    let manifest_metadata = manifest_metadata.map_err(|error| {
        format!(
            "run candidate has no inspectable manifest {}: {error}",
            manifest.display()
        )
    })?;
    let journal_metadata = journal_metadata.map_err(|error| {
        format!(
            "run candidate has no inspectable journal {}: {error}",
            journal.display()
        )
    })?;
    for (path, metadata, label) in [
        (&manifest, manifest_metadata, "manifest"),
        (&journal, journal_metadata, "journal"),
    ] {
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "run {label} must be a regular file, not a symlink or special file: {}",
                path.display()
            ));
        }
        let resolved = fs::canonicalize(path)
            .map_err(|error| format!("cannot resolve run {label} {}: {error}", path.display()))?;
        if resolved.parent() != Some(run_dir) {
            return Err(format!(
                "run {label} escapes its run directory: {}",
                resolved.display()
            ));
        }
    }
    Ok(true)
}

struct ActiveConnection(Arc<AtomicUsize>);

impl Drop for ActiveConnection {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) struct DebugRun {
    manifest: Vec<u8>,
    journal: Mutex<JournalState>,
    sources: Option<SourceStore>,
}

#[derive(Clone)]
struct JournalCursor {
    seq: u64,
    offset: u64,
    chain_hash: [u8; 32],
    prefix_digest: Sha256,
}

impl Default for JournalCursor {
    fn default() -> JournalCursor {
        JournalCursor {
            seq: 0,
            offset: 0,
            chain_hash: journal_chain_seed(),
            prefix_digest: Sha256::new(),
        }
    }
}

impl JournalCursor {
    fn content_anchor(&self) -> [u8; 32] {
        self.prefix_digest.clone().finalize().into()
    }
}

#[derive(Clone, Copy)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl FileStamp {
    fn from_metadata(metadata: &Metadata) -> FileStamp {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        FileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
        }
    }

    fn same_identity(self, other: FileStamp) -> bool {
        #[cfg(unix)]
        {
            self.device == other.device && self.inode == other.inode
        }
        #[cfg(not(unix))]
        {
            true
        }
    }
}

#[derive(Debug)]
pub(crate) struct JournalReadError {
    kind: &'static str,
    message: String,
}

impl JournalReadError {
    fn new(kind: &'static str, message: impl Into<String>) -> JournalReadError {
        JournalReadError {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for JournalReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.message)
    }
}

struct JournalState {
    file: File,
    checkpoints: Vec<JournalCursor>,
    stamp: FileStamp,
}

struct SourceStore {
    index: Mutex<VerifiedSourceFile>,
    sources: BTreeMap<String, SourceArtifact>,
}

struct SourceArtifact {
    module_id: String,
    digest_hex: String,
    origin_label: String,
    file: Mutex<VerifiedSourceFile>,
}

/// Parsed per-entry lineage from the pinned index: `file`, `stdlib`, or
/// `patch:<id>`. Anything else is a typed validation failure.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StoredOrigin {
    File,
    Stdlib,
    Patch(String),
}

fn parse_source_origin(label: &str) -> Result<StoredOrigin, String> {
    match label {
        "file" => Ok(StoredOrigin::File),
        "stdlib" => Ok(StoredOrigin::Stdlib),
        _ => {
            let Some(id) = label.strip_prefix("patch:") else {
                return Err(format!(
                    "source snapshot entry has an unsupported origin {label:?}"
                ));
            };
            if id.is_empty()
                || id.chars().count() > MAX_PATCH_LINEAGE_ID_CHARS
                || id.chars().any(char::is_control)
            {
                return Err("source snapshot entry has an invalid patch origin id".into());
            }
            Ok(StoredOrigin::Patch(id.to_string()))
        }
    }
}

struct VerifiedSourceFile {
    file: File,
    path: PathBuf,
    stamp: FileStamp,
    expected_bytes: u64,
    expected_digest: [u8; 32],
    max_bytes: u64,
    label: String,
}

#[derive(Debug)]
struct SourceReadError {
    kind: &'static str,
    message: String,
}

impl SourceReadError {
    fn new(kind: &'static str, message: impl Into<String>) -> SourceReadError {
        SourceReadError {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SourceReadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.kind, self.message)
    }
}

impl DebugRun {
    /// Open and validate one run directory: manifest schema/integrity, run-id
    /// ↔ directory identity, and — when a source snapshot is pinned — every
    /// source byte, recomputed content ID, origin lineage, and provenance
    /// digest. Shared by the HTTP inspector and the replay verifier.
    pub(crate) fn open(run_dir: &Path) -> Result<DebugRun, String> {
        let metadata = fs::symlink_metadata(run_dir).map_err(|error| {
            format!(
                "cannot inspect run directory {}: {error}",
                run_dir.display()
            )
        })?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("debug target must be a real run directory, not a symlink".into());
        }
        let run_dir = fs::canonicalize(run_dir)
            .map_err(|error| format!("cannot resolve run directory: {error}"))?;
        let mut manifest_file = open_fixed_file(
            &run_dir,
            "manifest.json",
            MAX_MANIFEST_BYTES,
            "run manifest",
        )?;
        let manifest = read_fixed_file(&mut manifest_file, MAX_MANIFEST_BYTES, "run manifest")?;
        let manifest_text = std::str::from_utf8(&manifest)
            .map_err(|_| "run manifest is not valid UTF-8".to_string())?;
        validate_json_depth(manifest_text)?;
        let parsed = json::parse(manifest_text)
            .map_err(|error| format!("invalid run manifest JSON: {error}"))?;
        require_string(&parsed, "schema", MANIFEST_SCHEMA)?;
        require_string(&parsed, "event_schema", EVENT_SCHEMA)?;
        require_string(&parsed, "journal_path", "journal.jsonl")?;
        validate_manifest_integrity(&parsed)?;
        for field in ["project", "started_at"] {
            bounded_string(&parsed, field, 512)?;
        }
        for field in ["parent_run_id", "track_id"] {
            optional_bounded_string(&parsed, field, 512)?;
        }
        let run_id = bounded_string(&parsed, "run_id", 512)?;
        if run_dir.file_name().and_then(|name| name.to_str()) != Some(run_id.as_str()) {
            return Err("run manifest id does not match its directory name".into());
        }
        let sources = SourceStore::open(&run_dir, &parsed, &run_id)?;
        let mut journal =
            open_fixed_file(&run_dir, "journal.jsonl", MAX_JOURNAL_BYTES, "run journal")?;
        validate_first_event(&mut journal).map_err(|error| error.to_string())?;
        let stamp = FileStamp::from_metadata(
            &journal
                .metadata()
                .map_err(|error| format!("cannot inspect open run journal: {error}"))?,
        );
        Ok(DebugRun {
            manifest,
            journal: Mutex::new(JournalState {
                file: journal,
                checkpoints: vec![JournalCursor::default()],
                stamp,
            }),
            sources,
        })
    }

    /// The exact validated manifest bytes this run was opened with.
    pub(crate) fn manifest_bytes(&self) -> &[u8] {
        &self.manifest
    }

    /// Sequentially validate every journal record from the chain seed and
    /// hand each validated event to `visit`. Enforces the same byte, line,
    /// identity, sequence, and SHA-256 chain rules as the events API; a
    /// missing terminal newline is a typed failure because replay evidence
    /// requires a completely written journal. Returns the final sequence
    /// number (the event count).
    pub(crate) fn scan_events(
        &self,
        mut visit: impl FnMut(&ValidatedEvent) -> Result<(), String>,
    ) -> Result<u64, JournalReadError> {
        let mut journal = self.journal.lock().map_err(|_| {
            JournalReadError::new("journal.unavailable", "debug journal lock is poisoned")
        })?;
        let metadata = journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot inspect open run journal: {error}"),
            )
        })?;
        if metadata.len() > MAX_JOURNAL_BYTES {
            return Err(JournalReadError::new(
                "journal.file_too_large",
                format!("run journal exceeds the {MAX_JOURNAL_BYTES}-byte limit"),
            ));
        }
        let current_stamp = FileStamp::from_metadata(&metadata);
        if !journal.stamp.same_identity(current_stamp) {
            return Err(JournalReadError::new(
                "journal.file_replaced",
                "the open journal file identity changed",
            ));
        }
        journal.file.seek(SeekFrom::Start(0)).map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot seek run journal: {error}"),
            )
        })?;
        let mut reader = BufReader::new(&mut journal.file);
        let mut chain = journal_chain_seed();
        let mut seq = 0_u64;
        while let Some(line) = read_bounded_line(&mut reader)? {
            if !line.complete {
                return Err(JournalReadError::new(
                    "journal.truncated_record",
                    "replay evidence requires a complete newline-terminated journal",
                ));
            }
            let text = std::str::from_utf8(&line.bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            let expected = seq.checked_add(1).ok_or_else(|| {
                JournalReadError::new("journal.sequence_overflow", "journal sequence overflowed")
            })?;
            let event = validate_event(text, expected, chain)?;
            chain = event.chain_hash;
            seq = event.seq;
            visit(&event).map_err(|message| {
                JournalReadError::new("journal.replay_projection", message)
            })?;
        }
        Ok(seq)
    }

    fn events_page(&self, after: u64, limit: usize) -> Result<Vec<u8>, JournalReadError> {
        self.events_page_with_scan_limit(after, limit, MAX_SCAN_BYTES)
    }

    fn events_page_with_scan_limit(
        &self,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
    ) -> Result<Vec<u8>, JournalReadError> {
        let mut journal = self.journal.lock().map_err(|_| {
            JournalReadError::new("journal.unavailable", "debug journal lock is poisoned")
        })?;
        let metadata = journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot inspect open run journal: {error}"),
            )
        })?;
        let current_stamp = FileStamp::from_metadata(&metadata);
        let file_len = current_stamp.len;
        if file_len > MAX_JOURNAL_BYTES {
            return Err(JournalReadError::new(
                "journal.file_too_large",
                format!("run journal exceeds the {MAX_JOURNAL_BYTES}-byte limit"),
            ));
        }
        if !journal.stamp.same_identity(current_stamp) {
            return Err(JournalReadError::new(
                "journal.file_replaced",
                "the open journal file identity changed",
            ));
        }
        if file_len < journal.stamp.len {
            let previous_len = journal.stamp.len;
            journal.checkpoints.truncate(1);
            journal.stamp = current_stamp;
            return Err(JournalReadError::new(
                "journal.file_truncated",
                format!(
                    "run journal shrank from {} to {file_len} bytes",
                    previous_len
                ),
            ));
        }
        let same_length_metadata_changed = file_len == journal.stamp.len
            && (current_stamp.modified != journal.stamp.modified
                || current_stamp.modified.is_none());
        if same_length_metadata_changed {
            let checkpoint = journal.checkpoints.last().cloned().unwrap_or_default();
            if checkpoint.offset > 0 && !verify_prefix_anchor(&mut journal.file, &checkpoint)? {
                journal.checkpoints.truncate(1);
                journal.stamp = current_stamp;
                return Err(JournalReadError::new(
                    "journal.cached_prefix_changed",
                    format!(
                        "journal content before cached byte {} changed after validation",
                        checkpoint.offset
                    ),
                ));
            }
        }
        journal.stamp = current_stamp;
        let start = journal
            .checkpoints
            .iter()
            .rev()
            .cloned()
            .find(|checkpoint| checkpoint.seq <= after && checkpoint.offset <= file_len)
            .unwrap_or_default();
        let start_offset = start.offset;
        journal
            .file
            .seek(SeekFrom::Start(start_offset))
            .map_err(|error| {
                JournalReadError::new(
                    "journal.io_error",
                    format!("cannot seek run journal: {error}"),
                )
            })?;
        let mut indexed_offset = journal
            .checkpoints
            .last()
            .map_or(0, |checkpoint| checkpoint.offset);
        let mut reader = BufReader::new(&mut journal.file);
        let mut events = Vec::new();
        let mut events_bytes = 512;
        let mut next_after = after;
        let mut scanned = 0;
        let mut prior_seq = start.seq;
        let mut chain_hash = start.chain_hash;
        let mut prefix_digest = start.prefix_digest.clone();
        let mut new_checkpoints = Vec::new();
        let mut scan_truncated = false;
        let mut page_truncated = false;
        while events.len() < limit {
            let Some(line) = read_bounded_line(&mut reader)? else {
                break;
            };
            scanned += line.consumed;
            if scanned > max_scan_bytes {
                scan_truncated = true;
                break;
            }
            if !line.complete {
                return Err(JournalReadError::new(
                    "journal.truncated_record",
                    format!(
                        "journal record beginning at byte {} is not newline-terminated",
                        start_offset + (scanned - line.consumed) as u64
                    ),
                ));
            }
            let text = std::str::from_utf8(&line.bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            let expected_seq = prior_seq.checked_add(1).ok_or_else(|| {
                JournalReadError::new("journal.sequence_overflow", "journal sequence overflowed")
            })?;
            let validated = validate_event(text, expected_seq, chain_hash)?;
            let seq = validated.seq;
            chain_hash = validated.chain_hash;
            prefix_digest.update(&line.bytes);
            prefix_digest.update(b"\n");
            prior_seq = seq;
            let event_offset = start_offset + scanned as u64;
            if event_offset > MAX_JOURNAL_BYTES {
                return Err(JournalReadError::new(
                    "journal.file_too_large",
                    format!("run journal grew beyond the {MAX_JOURNAL_BYTES}-byte limit"),
                ));
            }
            if event_offset.saturating_sub(indexed_offset) >= CHECKPOINT_STRIDE_BYTES {
                new_checkpoints.push(JournalCursor {
                    seq,
                    offset: event_offset,
                    chain_hash,
                    prefix_digest: prefix_digest.clone(),
                });
                indexed_offset = event_offset;
            }
            if seq > after {
                if events_bytes + text.len() + 1 > MAX_PAGE_BYTES {
                    page_truncated = true;
                    break;
                }
                events_bytes += text.len() + 1;
                events.push(text.to_string());
                next_after = seq;
            }
        }
        drop(reader);
        for checkpoint in new_checkpoints {
            let last = journal.checkpoints.last().cloned().unwrap_or_default();
            if checkpoint.seq > last.seq
                && checkpoint.offset > last.offset
                && journal.checkpoints.len() < MAX_CHECKPOINTS
            {
                journal.checkpoints.push(checkpoint);
            }
        }
        debug_assert!(journal.checkpoints.len() <= MAX_CHECKPOINTS);
        let body = format!(
            "{{\"schema\":\"{API_SCHEMA}\",\"integrity\":{{\"manifest\":\"{JOURNAL_INTEGRITY_SCHEMA}\",\"sequence\":\"contiguous\",\"chain\":\"sha256_verified\"}},\"events\":[{}],\"next_after\":{next_after},\"has_more\":{},\"scan_truncated\":{scan_truncated},\"page_truncated\":{page_truncated}}}",
            events.join(","),
            events.len() == limit || scan_truncated || page_truncated,
        );
        Ok(body.into_bytes())
    }

    fn source_index(&self) -> Result<Vec<u8>, SourceReadError> {
        let Some(sources) = &self.sources else {
            return Err(SourceReadError::new(
                "source.unavailable",
                "this run has no immutable source snapshot",
            ));
        };
        sources.read_index()
    }

    fn source(&self, source_id: &str) -> Result<Vec<u8>, SourceReadError> {
        let Some(sources) = &self.sources else {
            return Err(SourceReadError::new(
                "source.unavailable",
                "this run has no immutable source snapshot",
            ));
        };
        sources.read_source(source_id)
    }
}

impl SourceStore {
    fn open(run_dir: &Path, manifest: &Value, run_id: &str) -> Result<Option<SourceStore>, String> {
        let Some(snapshot) = field(manifest, "source_snapshot")? else {
            return Ok(None);
        };
        require_object_fields(
            &snapshot,
            &["schema", "path", "sha256", "bytes"],
            "manifest source snapshot",
        )?;
        require_string(&snapshot, "schema", SOURCE_SNAPSHOT_SCHEMA)?;
        require_string(&snapshot, "path", SOURCE_INDEX_PATH)?;
        let index_digest_hex = bounded_string(&snapshot, "sha256", 64)?;
        let index_digest = canonical_sha256(&index_digest_hex, "source snapshot index")?;
        let index_bytes = bounded_integer(&snapshot, "bytes", MAX_SOURCE_INDEX_BYTES)?;
        let sources_dir = run_dir.join("sources");
        require_real_directory(&sources_dir, "source snapshot directory")?;
        let sources_dir = fs::canonicalize(&sources_dir)
            .map_err(|error| format!("cannot resolve source snapshot directory: {error}"))?;
        if sources_dir.parent() != Some(run_dir) {
            return Err("source snapshot directory escapes its run directory".into());
        }
        let mut index = VerifiedSourceFile::open(
            &sources_dir,
            "index.json",
            index_bytes,
            index_digest,
            MAX_SOURCE_INDEX_BYTES,
            "source snapshot index",
        )?;
        // Unix exposes stable device/inode pairs, so the index and every source
        // must be physically distinct. On other platforms std has no portable
        // file identity, so bounded fixed-name/digest/reparse checks remain the
        // enforced guarantees and hardlink alias detection is unavailable.
        #[cfg(unix)]
        let mut physical_files = BTreeSet::from([(index.stamp.device, index.stamp.inode)]);
        let index_body = index.read().map_err(|error| error.message)?;
        let index_text = std::str::from_utf8(&index_body)
            .map_err(|_| "source snapshot index is not valid UTF-8".to_string())?;
        validate_json_depth(index_text)?;
        let parsed = json::parse(index_text)
            .map_err(|error| format!("invalid source snapshot index JSON: {error}"))?;
        require_object_fields(
            &parsed,
            &[
                "schema",
                "run_id",
                "source_count",
                "total_bytes",
                "declaration_count",
                "sources",
            ],
            "source snapshot index",
        )?;
        require_string(&parsed, "schema", SOURCE_SNAPSHOT_SCHEMA)?;
        require_string(&parsed, "run_id", run_id)?;
        let source_count = bounded_integer(&parsed, "source_count", MAX_SNAPSHOT_SOURCES as u64)?;
        let expected_total = bounded_integer(&parsed, "total_bytes", MAX_SNAPSHOT_TOTAL_BYTES)?;
        let expected_declarations = bounded_integer(
            &parsed,
            "declaration_count",
            MAX_SNAPSHOT_DECLARATIONS as u64,
        )?;
        let Some(Value::List(source_values)) = field(&parsed, "sources")? else {
            return Err("source snapshot index field \"sources\" must be an array".into());
        };
        let source_values = source_values.borrow();
        if source_values.len() != source_count as usize {
            return Err("source snapshot source_count does not match its source array".into());
        }
        let mut source_ids = BTreeSet::new();
        let mut module_ids = BTreeSet::new();
        let mut sources = BTreeMap::new();
        let mut total_bytes = 0_u64;
        let mut declaration_count = 0_u64;
        let mut source_set = Vec::with_capacity(source_values.len());
        let mut origins = BTreeMap::new();
        for source in source_values.iter() {
            require_object_fields(
                source,
                &[
                    "source_id",
                    "module_id",
                    "origin",
                    "content_path",
                    "sha256",
                    "bytes",
                    "declarations",
                ],
                "source snapshot entry",
            )?;
            let source_id = bounded_string(source, "source_id", SOURCE_ID_PREFIX.len() + 64)?;
            if !valid_source_id(&source_id) || !source_ids.insert(source_id.clone()) {
                return Err("source snapshot contains an invalid or duplicate source id".into());
            }
            let module_id = bounded_string(source, "module_id", MAX_MODULE_ID_CHARS)?;
            if module_id.chars().any(char::is_control) || !module_ids.insert(module_id.clone()) {
                return Err("source snapshot contains an invalid or duplicate module id".into());
            }
            let origin_label = bounded_string(source, "origin", MAX_ORIGIN_CHARS)?;
            let origin = parse_source_origin(&origin_label)?;
            let expected_path = format!("sources/{source_id}.sema");
            require_string(source, "content_path", &expected_path)?;
            let digest_hex = bounded_string(source, "sha256", 64)?;
            let digest = canonical_sha256(&digest_hex, "source snapshot file")?;
            let bytes = bounded_integer(source, "bytes", MAX_SNAPSHOT_SOURCE_BYTES)?;
            total_bytes = total_bytes
                .checked_add(bytes)
                .ok_or_else(|| "source snapshot byte count overflowed".to_string())?;
            if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES {
                return Err("source snapshot exceeds its aggregate byte limit".into());
            }
            let spans = validate_declarations(source, bytes, &mut declaration_count)?;
            let filename = format!("{source_id}.sema");
            let mut file = VerifiedSourceFile::open(
                &sources_dir,
                &filename,
                bytes,
                digest,
                MAX_SNAPSHOT_SOURCE_BYTES,
                &format!("source snapshot {source_id}"),
            )?;
            let body = file.read().map_err(|error| error.to_string())?;
            let text = std::str::from_utf8(&body)
                .map_err(|_| format!("source snapshot {source_id} is not valid UTF-8"))?;
            if stable_source_id(&module_id, text) != source_id {
                return Err(format!(
                    "source snapshot {source_id} does not match its domain-separated module/content identity"
                ));
            }
            #[cfg(unix)]
            if !physical_files.insert((file.stamp.device, file.stamp.inode)) {
                return Err(format!(
                    "source snapshot {source_id} aliases another artifact through a hardlink"
                ));
            }
            if spans
                .iter()
                .any(|(start, end)| !text.is_char_boundary(*start) || !text.is_char_boundary(*end))
            {
                return Err(format!(
                    "source snapshot {source_id} has a declaration span inside a UTF-8 code point"
                ));
            }
            source_set.push((module_id.clone(), source_id.clone()));
            origins.insert(module_id.clone(), origin);
            sources.insert(
                source_id,
                SourceArtifact {
                    module_id,
                    digest_hex,
                    origin_label,
                    file: Mutex::new(file),
                },
            );
        }
        if total_bytes != expected_total || declaration_count != expected_declarations {
            return Err("source snapshot aggregate counts do not match the index".into());
        }
        validate_execution_provenance(manifest, &source_set, &origins)?;
        Ok(Some(SourceStore {
            index: Mutex::new(index),
            sources,
        }))
    }

    fn read_index(&self) -> Result<Vec<u8>, SourceReadError> {
        self.index
            .lock()
            .map_err(|_| SourceReadError::new("source.unavailable", "source index lock poisoned"))?
            .read()
    }

    fn read_source(&self, source_id: &str) -> Result<Vec<u8>, SourceReadError> {
        let Some(source) = self.sources.get(source_id) else {
            return Err(SourceReadError::new(
                "source.not_found",
                "source id is not present in this run snapshot",
            ));
        };
        let bytes = source
            .file
            .lock()
            .map_err(|_| SourceReadError::new("source.unavailable", "source file lock poisoned"))?
            .read()?;
        let text = std::str::from_utf8(&bytes).map_err(|_| {
            SourceReadError::new("source.invalid_utf8", "source snapshot is not valid UTF-8")
        })?;
        let body = format!(
            "{{\"schema\":\"{SOURCE_API_SCHEMA}\",\"source_id\":\"{}\",\"module_id\":\"{}\",\"origin\":\"{}\",\"sha256\":\"{}\",\"bytes\":{},\"source\":\"{}\"}}",
            json::escape(source_id),
            json::escape(&source.module_id),
            json::escape(&source.origin_label),
            source.digest_hex,
            bytes.len(),
            json::escape(text),
        )
        .into_bytes();
        if body.len() > MAX_SOURCE_RESPONSE_BYTES {
            return Err(SourceReadError::new(
                "source.response_too_large",
                format!("source response exceeds the {MAX_SOURCE_RESPONSE_BYTES}-byte limit"),
            ));
        }
        Ok(body)
    }
}

impl VerifiedSourceFile {
    fn open(
        directory: &Path,
        filename: &str,
        expected_bytes: u64,
        expected_digest: [u8; 32],
        max_bytes: u64,
        label: &str,
    ) -> Result<VerifiedSourceFile, String> {
        if filename.is_empty()
            || filename.contains("..")
            || !filename
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        {
            return Err(format!("{label} has an invalid fixed filename"));
        }
        if expected_bytes > max_bytes {
            return Err(format!("{label} exceeds the {max_bytes}-byte limit"));
        }
        let file = open_fixed_file(directory, filename, max_bytes, label)?;
        let stamp = FileStamp::from_metadata(
            &file
                .metadata()
                .map_err(|error| format!("cannot inspect open {label}: {error}"))?,
        );
        if stamp.len != expected_bytes {
            return Err(format!("{label} byte count does not match its index"));
        }
        let mut artifact = VerifiedSourceFile {
            file,
            path: directory.join(filename),
            stamp,
            expected_bytes,
            expected_digest,
            max_bytes,
            label: label.to_string(),
        };
        artifact.read().map_err(|error| error.message)?;
        Ok(artifact)
    }

    fn read(&mut self) -> Result<Vec<u8>, SourceReadError> {
        let named = fs::symlink_metadata(&self.path).map_err(|error| {
            SourceReadError::new(
                "source.unavailable",
                format!("cannot inspect {}: {error}", self.label),
            )
        })?;
        if named.file_type().is_symlink() || !named.is_file() {
            return Err(SourceReadError::new(
                "source.file_replaced",
                format!("{} is no longer a regular file", self.label),
            ));
        }
        if named.len() != self.expected_bytes || named.len() > self.max_bytes {
            return Err(SourceReadError::new(
                "source.size_changed",
                format!("{} byte count changed", self.label),
            ));
        }
        let opened = self.file.metadata().map_err(|error| {
            SourceReadError::new(
                "source.unavailable",
                format!("cannot inspect open {}: {error}", self.label),
            )
        })?;
        let named_stamp = FileStamp::from_metadata(&named);
        let opened_stamp = FileStamp::from_metadata(&opened);
        if !self.stamp.same_identity(opened_stamp) || !opened_stamp.same_identity(named_stamp) {
            return Err(SourceReadError::new(
                "source.file_replaced",
                format!("{} file identity changed", self.label),
            ));
        }
        self.file.seek(SeekFrom::Start(0)).map_err(|error| {
            SourceReadError::new(
                "source.io_error",
                format!("cannot seek {}: {error}", self.label),
            )
        })?;
        let mut bytes = Vec::with_capacity(self.expected_bytes as usize);
        Read::by_ref(&mut self.file)
            .take(self.expected_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                SourceReadError::new(
                    "source.io_error",
                    format!("cannot read {}: {error}", self.label),
                )
            })?;
        if bytes.len() as u64 != self.expected_bytes {
            return Err(SourceReadError::new(
                "source.size_changed",
                format!("{} byte count changed while reading", self.label),
            ));
        }
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if digest != self.expected_digest {
            return Err(SourceReadError::new(
                "source.content_changed",
                format!("{} content does not match its pinned SHA-256", self.label),
            ));
        }
        Ok(bytes)
    }
}

fn validate_declarations(
    source: &Value,
    source_bytes: u64,
    aggregate: &mut u64,
) -> Result<Vec<(usize, usize)>, String> {
    let Some(Value::List(declarations)) = field(source, "declarations")? else {
        return Err("source snapshot declarations must be an array".into());
    };
    let declarations = declarations.borrow();
    if declarations.len() > MAX_DECLARATIONS_PER_SOURCE {
        return Err("source snapshot exceeds its per-source declaration limit".into());
    }
    *aggregate = aggregate
        .checked_add(declarations.len() as u64)
        .ok_or_else(|| "source snapshot declaration count overflowed".to_string())?;
    if *aggregate > MAX_SNAPSHOT_DECLARATIONS as u64 {
        return Err("source snapshot exceeds its aggregate declaration limit".into());
    }
    let mut spans = Vec::with_capacity(declarations.len());
    for declaration in declarations.iter() {
        require_object_fields(declaration, &["kind", "name", "span"], "source declaration")?;
        let kind = bounded_string(declaration, "kind", 64)?;
        let name = bounded_string(declaration, "name", MAX_DECLARATION_NAME_CHARS)?;
        if kind.chars().any(char::is_control) || name.chars().any(char::is_control) {
            return Err("source declaration labels contain control characters".into());
        }
        let Some(span) = field(declaration, "span")? else {
            return Err("source declaration is missing its span".into());
        };
        require_object_fields(&span, &["start", "end"], "source declaration span")?;
        let start = bounded_integer(&span, "start", source_bytes)?;
        let end = bounded_integer(&span, "end", source_bytes)?;
        if start > end {
            return Err("source declaration span starts after it ends".into());
        }
        spans.push((start as usize, end as usize));
    }
    Ok(spans)
}

fn validate_execution_provenance(
    manifest: &Value,
    source_set: &[(String, String)],
    origins: &BTreeMap<String, StoredOrigin>,
) -> Result<(), String> {
    let Some(provenance) = field(manifest, "execution_provenance")? else {
        return Err("source snapshot is missing execution provenance".into());
    };
    require_object_fields(
        &provenance,
        &[
            "schema",
            "capture_phase",
            "source_fidelity",
            "runtime_implementation",
            "runtime_version",
            "parser",
            "stdlib",
            "source_set",
            "base_ast",
            "effective_ast",
            "patch_lineage",
        ],
        "execution provenance",
    )?;
    require_string(&provenance, "schema", EXECUTION_PROVENANCE_SCHEMA)?;
    require_string(
        &provenance,
        "capture_phase",
        "after_persistent_patch_replay_before_module_top_level",
    )?;
    require_string(&provenance, "source_fidelity", "immutable_original")?;
    require_string(&provenance, "runtime_implementation", "sema-runtime")?;
    bounded_string(&provenance, "runtime_version", 64)?;
    let encoded = json::try_to_json(&provenance)
        .map_err(|error| format!("cannot validate execution provenance size: {error}"))?;
    if encoded.len() > MAX_EXECUTION_PROVENANCE_BYTES {
        return Err(format!(
            "execution provenance exceeds the {MAX_EXECUTION_PROVENANCE_BYTES}-byte limit"
        ));
    }

    let parser = required_field(&provenance, "parser")?;
    require_object_fields(
        &parser,
        &[
            "implementation",
            "version_availability",
            "version",
            "reason",
        ],
        "execution provenance parser",
    )?;
    require_string(&parser, "implementation", "sema-core")?;
    require_string(&parser, "version_availability", "unavailable")?;
    require_null(&parser, "version")?;
    require_string(&parser, "reason", PARSER_VERSION_REASON)?;

    let modules = source_set
        .iter()
        .map(|(module, _)| module.as_str())
        .collect::<BTreeSet<_>>();
    let source_by_module = source_set
        .iter()
        .map(|(module, source_id)| (module.as_str(), source_id.as_str()))
        .collect::<BTreeMap<_, _>>();
    let canonical_stdlib = crate::stdlib::STDLIB
        .iter()
        .map(|(module, source)| (*module, *source))
        .collect::<BTreeMap<_, _>>();
    let stdlib = required_field(&provenance, "stdlib")?;
    require_object_fields(
        &stdlib,
        &["status", "embedded_module_ids", "shadowed_module_ids"],
        "execution provenance stdlib",
    )?;
    require_string(
        &stdlib,
        "status",
        "canonical_embedded_content_or_explicit_shadow",
    )?;
    let embedded = bounded_string_array(
        &stdlib,
        "embedded_module_ids",
        MAX_SNAPSHOT_SOURCES,
        MAX_MODULE_ID_CHARS,
        MAX_PROVENANCE_STDLIB_LABEL_BYTES,
    )?;
    let shadowed = bounded_string_array(
        &stdlib,
        "shadowed_module_ids",
        MAX_SNAPSHOT_SOURCES,
        MAX_MODULE_ID_CHARS,
        MAX_PROVENANCE_STDLIB_LABEL_BYTES,
    )?;
    let mut classified = BTreeSet::new();
    for module in embedded.iter().chain(&shadowed) {
        if !modules.contains(module.as_str()) || !classified.insert(module.as_str()) {
            return Err(
                "execution provenance stdlib classification is absent or duplicated".into(),
            );
        }
    }
    if classified.len() != canonical_stdlib.len()
        || canonical_stdlib
            .keys()
            .any(|module| !classified.contains(module))
    {
        return Err("execution provenance stdlib classification is incomplete".into());
    }
    // Per-entry origins and the provenance stdlib catalog must agree exactly:
    // `stdlib` origin ⇔ embedded classification; an explicit shadow is a
    // project `file`.
    for module in &embedded {
        if origins.get(module.as_str()) != Some(&StoredOrigin::Stdlib) {
            return Err(format!(
                "embedded stdlib module {module:?} does not carry the stdlib origin"
            ));
        }
    }
    for module in &shadowed {
        if origins.get(module.as_str()) != Some(&StoredOrigin::File) {
            return Err(format!(
                "shadowed stdlib module {module:?} must carry the file origin"
            ));
        }
    }
    for (module, origin) in origins {
        if matches!(origin, StoredOrigin::Stdlib)
            && !embedded.iter().any(|embedded| embedded == module)
        {
            return Err(format!(
                "source snapshot marks {module:?} as stdlib without an embedded classification"
            ));
        }
    }
    for module in &embedded {
        let canonical_source = canonical_stdlib.get(module.as_str()).ok_or_else(|| {
            "execution provenance classifies an unknown stdlib module".to_string()
        })?;
        let expected_id = stable_source_id(module, canonical_source);
        if source_by_module.get(module.as_str()) != Some(&expected_id.as_str()) {
            return Err("execution provenance embedded stdlib content is not canonical".into());
        }
    }
    for module in &shadowed {
        let canonical_source = canonical_stdlib.get(module.as_str()).ok_or_else(|| {
            "execution provenance classifies an unknown stdlib module".to_string()
        })?;
        let canonical_id = stable_source_id(module, canonical_source);
        if source_by_module.get(module.as_str()) == Some(&canonical_id.as_str()) {
            return Err("execution provenance shadowed stdlib content is canonical".into());
        }
    }
    let classified_bytes = embedded
        .iter()
        .chain(&shadowed)
        .try_fold(0_usize, |total, module| total.checked_add(module.len()))
        .ok_or_else(|| "execution provenance stdlib byte count overflowed".to_string())?;
    if classified_bytes > MAX_PROVENANCE_STDLIB_LABEL_BYTES {
        return Err("execution provenance stdlib labels exceed their aggregate limit".into());
    }

    let source_digest = required_field(&provenance, "source_set")?;
    require_object_fields(
        &source_digest,
        &["availability", "algorithm", "domain", "sha256"],
        "execution provenance source set",
    )?;
    require_string(&source_digest, "availability", "pinned")?;
    require_string(&source_digest, "algorithm", "sha256")?;
    require_string(&source_digest, "domain", SOURCE_SET_DIGEST_DOMAIN)?;
    let digest = bounded_string(&source_digest, "sha256", 64)?;
    canonical_sha256(&digest, "execution provenance source set")?;
    if digest != source_set_digest(source_set) {
        return Err("execution provenance source-set SHA-256 does not match its sources".into());
    }

    let base_ast = required_field(&provenance, "base_ast")?;
    require_unavailable_ast(
        &base_ast,
        "unavailable_no_canonical_serialization",
        BASE_AST_REASON,
        "execution provenance base AST",
    )?;

    let patch_lineage = required_field(&provenance, "patch_lineage")?;
    require_object_fields(
        &patch_lineage,
        &[
            "availability",
            "algorithm",
            "domain",
            "sha256",
            "count",
            "patch_ids",
            "mutable_after_publication",
            "reason",
        ],
        "execution provenance patch lineage",
    )?;
    require_string(&patch_lineage, "algorithm", "sha256")?;
    require_string(&patch_lineage, "domain", PATCH_LINEAGE_DIGEST_DOMAIN)?;
    let availability = bounded_string(&patch_lineage, "availability", 64)?;
    let (mode, expected_mutable, expected_reason) = match availability.as_str() {
        "not_applicable" => (PatchMode::Staged, false, PATCH_STAGED_REASON),
        "none_at_publication" => (PatchMode::Live, true, PATCH_LIVE_REASON),
        "verified_at_publication" => (PatchMode::Persistent, true, PATCH_PERSISTENT_REASON),
        _ => return Err("execution provenance patch availability is unsupported".into()),
    };
    let patch_ids = bounded_string_array(
        &patch_lineage,
        "patch_ids",
        MAX_PATCH_LINEAGE_IDS,
        MAX_PATCH_LINEAGE_ID_CHARS,
        MAX_PROVENANCE_PATCH_ID_BYTES,
    )?;
    let expected_count = bounded_integer(&patch_lineage, "count", MAX_PATCH_LINEAGE_IDS as u64)?;
    if patch_ids.len() != expected_count as usize {
        return Err("execution provenance patch count does not match patch_ids".into());
    }
    if !matches!(mode, PatchMode::Persistent) && !patch_ids.is_empty() {
        return Err("non-persistent execution provenance contains active patches".into());
    }
    let mut unique_patches = BTreeSet::new();
    if patch_ids
        .iter()
        .any(|id| id.chars().any(char::is_control) || !unique_patches.insert(id))
    {
        return Err("execution provenance contains an invalid or duplicate patch id".into());
    }
    if require_bool(&patch_lineage, "mutable_after_publication")? != expected_mutable {
        return Err("execution provenance patch mutability contradicts its mode".into());
    }
    require_string(&patch_lineage, "reason", expected_reason)?;
    let patch_digest = bounded_string(&patch_lineage, "sha256", 64)?;
    canonical_sha256(&patch_digest, "execution provenance patch lineage")?;
    if patch_digest != patch_lineage_digest(mode, &patch_ids) {
        return Err("execution provenance patch-lineage SHA-256 is invalid".into());
    }
    // Every recorded active patch id must appear as exactly one `patch:<id>`
    // source entry, and no entry may claim a patch outside the lineage.
    let mut origin_patches = BTreeMap::new();
    for (module, origin) in origins {
        if let StoredOrigin::Patch(id) = origin {
            if origin_patches.insert(id.as_str(), module).is_some() {
                return Err(format!(
                    "source snapshot records duplicate entries for patch {id:?}"
                ));
            }
        }
    }
    for id in &patch_ids {
        if !origin_patches.contains_key(id.as_str()) {
            return Err(format!(
                "source snapshot is missing the effective source for active patch {id:?}"
            ));
        }
    }
    if origin_patches.len() != patch_ids.len() {
        return Err("source snapshot records a patch origin outside the active lineage".into());
    }

    let effective_ast = required_field(&provenance, "effective_ast")?;
    let expected_effective = if patch_ids.is_empty() {
        "unavailable_no_canonical_serialization"
    } else {
        "unavailable_after_patch_overlay"
    };
    let expected_effective_reason = if patch_ids.is_empty() {
        if expected_mutable {
            EFFECTIVE_AST_MUTABLE_REASON
        } else {
            EFFECTIVE_AST_STABLE_REASON
        }
    } else {
        EFFECTIVE_AST_OVERLAY_REASON
    };
    require_unavailable_ast(
        &effective_ast,
        expected_effective,
        expected_effective_reason,
        "execution provenance effective AST",
    )
}

fn require_unavailable_ast(
    value: &Value,
    availability: &str,
    reason: &str,
    label: &str,
) -> Result<(), String> {
    require_object_fields(
        value,
        &["availability", "algorithm", "domain", "sha256", "reason"],
        label,
    )?;
    require_string(value, "availability", availability)?;
    require_string(value, "algorithm", "none")?;
    require_string(value, "domain", "none")?;
    require_null(value, "sha256")?;
    require_string(value, "reason", reason)?;
    Ok(())
}

fn bounded_string_array(
    value: &Value,
    name: &str,
    max_items: usize,
    max_chars: usize,
    max_bytes: usize,
) -> Result<Vec<String>, String> {
    let Some(Value::List(items)) = field(value, name)? else {
        return Err(format!("field {name:?} must be an array"));
    };
    let items = items.borrow();
    if items.len() > max_items {
        return Err(format!("field {name:?} exceeds its item limit"));
    }
    let mut result = Vec::with_capacity(items.len());
    let mut bytes = 0_usize;
    for item in items.iter() {
        let Value::Str(item) = item else {
            return Err(format!("field {name:?} must contain only strings"));
        };
        if item.is_empty() || item.chars().count() > max_chars || item.chars().any(char::is_control)
        {
            return Err(format!("field {name:?} contains an invalid string"));
        }
        bytes = bytes
            .checked_add(item.len())
            .ok_or_else(|| format!("field {name:?} byte count overflowed"))?;
        if bytes > max_bytes {
            return Err(format!("field {name:?} exceeds its aggregate byte limit"));
        }
        result.push((**item).clone());
    }
    Ok(result)
}

fn required_field(value: &Value, name: &str) -> Result<Value, String> {
    field(value, name)?.ok_or_else(|| format!("required field {name:?} is missing"))
}

fn require_null(value: &Value, name: &str) -> Result<(), String> {
    if matches!(field(value, name)?, Some(Value::None)) {
        Ok(())
    } else {
        Err(format!("field {name:?} must be null"))
    }
}

fn require_bool(value: &Value, name: &str) -> Result<bool, String> {
    match field(value, name)? {
        Some(Value::Bool(value)) => Ok(value),
        _ => Err(format!("field {name:?} must be a boolean")),
    }
}

fn require_object_fields(value: &Value, expected: &[&str], label: &str) -> Result<(), String> {
    let Value::Dict(fields) = value else {
        return Err(format!("{label} must be an object"));
    };
    let fields = fields.borrow();
    if fields.len() != expected.len() || expected.iter().any(|name| !fields.contains_key(*name)) {
        return Err(format!("{label} has missing or unexpected fields"));
    }
    Ok(())
}

fn bounded_integer(value: &Value, name: &str, max: u64) -> Result<u64, String> {
    let Some(Value::Int(number)) = field(value, name)? else {
        return Err(format!("field {name:?} must be a non-negative integer"));
    };
    let number = u64::try_from(number)
        .map_err(|_| format!("field {name:?} must be a non-negative integer"))?;
    if number > max {
        return Err(format!("field {name:?} exceeds the supported limit"));
    }
    Ok(number)
}

fn canonical_sha256(value: &str, label: &str) -> Result<[u8; 32], String> {
    decode_sha256(value).ok_or_else(|| format!("{label} SHA-256 must be 64 lowercase hex digits"))
}

fn valid_source_id(value: &str) -> bool {
    value.len() == SOURCE_ID_PREFIX.len() + 64
        && value.starts_with(SOURCE_ID_PREFIX)
        && value[SOURCE_ID_PREFIX.len()..]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn new_attach_token() -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    fill_secure_random(&mut bytes)?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        token.push(HEX[(byte >> 4) as usize] as char);
        token.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(token)
}

#[cfg(unix)]
fn fill_secure_random(bytes: &mut [u8]) -> Result<(), String> {
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(bytes))
        .map_err(|error| format!("cannot generate debugger attach authorization: {error}"))
}

#[cfg(windows)]
fn fill_secure_random(bytes: &mut [u8]) -> Result<(), String> {
    use std::ffi::c_void;

    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, length: u32, flags: u32)
            -> i32;
    }

    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x00000002;
    let length = u32::try_from(bytes.len())
        .map_err(|_| "debugger attach token request is too large".to_string())?;
    // SAFETY: BCryptGenRandom receives a valid writable slice for exactly `length` bytes,
    // with a null algorithm handle as required by BCRYPT_USE_SYSTEM_PREFERRED_RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            length,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "cannot generate debugger attach authorization: BCryptGenRandom status {status:#x}"
        ))
    }
}

#[cfg(not(any(unix, windows)))]
fn fill_secure_random(_bytes: &mut [u8]) -> Result<(), String> {
    Err("secure debugger attach authorization is unavailable on this platform".into())
}

fn open_fixed_file(
    run_dir: &Path,
    name: &str,
    max_bytes: u64,
    label: &str,
) -> Result<File, String> {
    let path = run_dir.join(name);
    let canonical =
        fs::canonicalize(&path).map_err(|error| format!("cannot resolve {label}: {error}"))?;
    if canonical.parent() != Some(run_dir) || canonical.file_name() != path.file_name() {
        return Err(format!("{label} escapes its run directory"));
    }
    let expected = fs::symlink_metadata(&canonical)
        .map_err(|error| format!("cannot inspect {label}: {error}"))?;
    if !expected.is_file() || expected.file_type().is_symlink() || expected.len() > max_bytes {
        return Err(format!(
            "{label} must be a regular non-symlink file within the {max_bytes}-byte limit"
        ));
    }
    let file = File::open(&canonical).map_err(|error| format!("cannot open {label}: {error}"))?;
    let opened = file
        .metadata()
        .map_err(|error| format!("cannot inspect open {label}: {error}"))?;
    if !opened.is_file() || opened.len() > max_bytes {
        return Err(format!("opened {label} is not a bounded regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if expected.dev() != opened.dev() || expected.ino() != opened.ino() {
            return Err(format!("{label} changed while it was being opened"));
        }
    }
    Ok(file)
}

fn read_fixed_file(file: &mut File, max_bytes: u64, label: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read {label}: {error}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("{label} grew beyond the {max_bytes}-byte limit"));
    }
    Ok(bytes)
}

pub(crate) fn field(value: &Value, name: &str) -> Result<Option<Value>, String> {
    let Value::Dict(fields) = value else {
        return Err("JSON document must be an object".into());
    };
    Ok(fields.borrow().get(name).cloned())
}

fn bounded_string(value: &Value, name: &str, max_chars: usize) -> Result<String, String> {
    let Some(Value::Str(text)) = field(value, name)? else {
        return Err(format!("manifest field {name:?} must be a string"));
    };
    if text.is_empty() || text.chars().count() > max_chars {
        return Err(format!("manifest field {name:?} has an invalid length"));
    }
    Ok((*text).clone())
}

fn optional_bounded_string(value: &Value, name: &str, max_chars: usize) -> Result<(), String> {
    let Some(value) = field(value, name)? else {
        return Ok(());
    };
    let Value::Str(text) = value else {
        return Err(format!("manifest field {name:?} must be a string"));
    };
    if text.is_empty() || text.chars().count() > max_chars {
        return Err(format!("manifest field {name:?} has an invalid length"));
    }
    Ok(())
}

fn require_string(value: &Value, name: &str, expected: &str) -> Result<(), String> {
    let actual = bounded_string(value, name, 512)?;
    if actual != expected {
        return Err(format!(
            "unsupported {name} {actual:?}; expected {expected:?}"
        ));
    }
    Ok(())
}

fn validate_manifest_integrity(manifest: &Value) -> Result<(), String> {
    let Some(integrity) = field(manifest, "integrity")? else {
        return Err("run manifest is missing its required integrity contract".into());
    };
    let Value::Dict(fields) = &integrity else {
        return Err("run manifest integrity contract must be an object".into());
    };
    if fields.borrow().len() != 4 {
        return Err("run manifest integrity contract has unexpected fields".into());
    }
    for (name, expected) in [
        ("schema", JOURNAL_INTEGRITY_SCHEMA),
        ("algorithm", "sha256"),
        ("chain", "required"),
        ("seed", JOURNAL_CHAIN_DOMAIN),
    ] {
        let Some(Value::Str(actual)) = field(&integrity, name)? else {
            return Err(format!(
                "run manifest integrity field {name:?} must be a string"
            ));
        };
        if actual.as_str() != expected {
            return Err(format!(
                "unsupported run manifest integrity {name} {:?}; expected {expected:?}",
                actual.as_str()
            ));
        }
    }
    Ok(())
}

fn verify_prefix_anchor(
    file: &mut File,
    checkpoint: &JournalCursor,
) -> Result<bool, JournalReadError> {
    file.seek(SeekFrom::Start(0)).map_err(|error| {
        JournalReadError::new(
            "journal.io_error",
            format!("cannot seek journal prefix for revalidation: {error}"),
        )
    })?;
    let mut digest = Sha256::new();
    let mut remaining = checkpoint.offset;
    let mut buffer = [0_u8; 64 * 1024];
    while remaining > 0 {
        let wanted = remaining.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..wanted]).map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot revalidate cached journal prefix: {error}"),
            )
        })?;
        if read == 0 {
            return Err(JournalReadError::new(
                "journal.file_truncated",
                "journal ended inside a cached prefix",
            ));
        }
        digest.update(&buffer[..read]);
        remaining -= read as u64;
    }
    let actual: [u8; 32] = digest.finalize().into();
    Ok(actual == checkpoint.content_anchor())
}

pub(crate) struct ValidatedEvent {
    pub(crate) seq: u64,
    pub(crate) chain_hash: [u8; 32],
    /// The parsed event object — every field, including the volatile
    /// envelope. Consumers (events API, replay digests) project from this one
    /// validated model rather than re-parsing with private semantics.
    pub(crate) parsed: Value,
}

fn event_field(value: &Value, name: &str) -> Result<Option<Value>, JournalReadError> {
    field(value, name).map_err(|error| JournalReadError::new("journal.invalid_event", error))
}

pub(crate) fn validate_event(
    text: &str,
    expected_seq: u64,
    previous_hash: [u8; 32],
) -> Result<ValidatedEvent, JournalReadError> {
    validate_json_depth(text)
        .map_err(|error| JournalReadError::new("journal.invalid_event", error))?;
    let parsed = json::parse(text).map_err(|error| {
        JournalReadError::new(
            "journal.invalid_json",
            format!("invalid journal JSON: {error}"),
        )
    })?;
    let Some(Value::Int(seq)) = event_field(&parsed, "seq")? else {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event seq must be an integer",
        ));
    };
    if !(1..=MAX_SAFE_JSON_INT).contains(&seq) {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event seq must be a positive JSON-safe integer",
        ));
    }
    match event_field(&parsed, "ts")? {
        Some(Value::Int(value)) if value >= 0 && value as f64 <= MAX_JAVASCRIPT_EPOCH_SECONDS => {}
        Some(Value::Float(value))
            if value.is_finite() && (0.0..=MAX_JAVASCRIPT_EPOCH_SECONDS).contains(&value) => {}
        _ => {
            return Err(JournalReadError::new(
                "journal.invalid_event",
                "journal event ts is outside the supported epoch range",
            ));
        }
    }
    let Some(Value::Str(kind)) = event_field(&parsed, "kind")? else {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event kind must be a string",
        ));
    };
    if kind.trim().is_empty() || kind.chars().count() > 128 {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event kind has an invalid length",
        ));
    }
    let seq = seq as u64;
    if seq != expected_seq {
        let (error_kind, relation) = if seq > expected_seq {
            ("journal.sequence_gap", "gap")
        } else {
            ("journal.sequence_rewind", "duplicate or rewind")
        };
        return Err(JournalReadError::new(
            error_kind,
            format!("journal sequence {relation}: expected event {expected_seq}, found {seq}"),
        ));
    }
    let chain_hash = verify_required_chain(text, seq, previous_hash)?;
    Ok(ValidatedEvent {
        seq,
        chain_hash,
        parsed,
    })
}

fn verify_required_chain(
    text: &str,
    seq: u64,
    expected_previous: [u8; 32],
) -> Result<[u8; 32], JournalReadError> {
    const PREVIOUS_MARKER: &str = ",\"prev\":\"";
    const HASH_MARKER: &str = "\",\"hash\":\"";
    let marker = text.rfind(PREVIOUS_MARKER).ok_or_else(|| {
        JournalReadError::new(
            "journal.chain_missing",
            format!("event {seq} is missing its manifest-required SHA-256 chain fields"),
        )
    })?;
    let prefix = &text[..marker];
    let suffix = &text[marker + PREVIOUS_MARKER.len()..];
    let (previous_hex, hash_suffix) = suffix.split_once(HASH_MARKER).ok_or_else(|| {
        JournalReadError::new(
            "journal.chain_malformed",
            format!("audit event {seq} has malformed SHA-256 chain fields"),
        )
    })?;
    let hash_hex = hash_suffix.strip_suffix("\"}").ok_or_else(|| {
        JournalReadError::new(
            "journal.chain_malformed",
            format!("audit event {seq} has trailing data after its SHA-256 chain"),
        )
    })?;
    let previous = decode_sha256(previous_hex).ok_or_else(|| {
        JournalReadError::new(
            "journal.chain_malformed",
            format!("audit event {seq} has a non-canonical previous hash"),
        )
    })?;
    let actual = decode_sha256(hash_hex).ok_or_else(|| {
        JournalReadError::new(
            "journal.chain_malformed",
            format!("audit event {seq} has a non-canonical event hash"),
        )
    })?;
    if previous != expected_previous {
        return Err(JournalReadError::new(
            "journal.chain_previous_mismatch",
            format!("audit event {seq} does not link to the preceding event"),
        ));
    }
    if actual != journal_chain_hash(&expected_previous, prefix) {
        return Err(JournalReadError::new(
            "journal.chain_hash_mismatch",
            format!("audit event {seq} content does not match its SHA-256 hash"),
        ));
    }
    Ok(actual)
}

fn decode_sha256(encoded: &str) -> Option<[u8; 32]> {
    if encoded.len() != 64 {
        return None;
    }
    let mut decoded = [0_u8; 32];
    for (index, pair) in encoded.as_bytes().chunks_exact(2).enumerate() {
        let high = decode_lower_hex(pair[0])?;
        let low = decode_lower_hex(pair[1])?;
        decoded[index] = (high << 4) | low;
    }
    Some(decoded)
}

fn decode_lower_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

pub(crate) fn validate_json_depth(text: &str) -> Result<(), String> {
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return Err(format!(
                        "JSON nesting exceeds the {MAX_JSON_DEPTH}-level limit"
                    ));
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

fn validate_first_event(file: &mut File) -> Result<(), JournalReadError> {
    file.seek(SeekFrom::Start(0)).map_err(|error| {
        JournalReadError::new(
            "journal.io_error",
            format!("cannot seek run journal: {error}"),
        )
    })?;
    let mut reader = BufReader::new(file);
    if let Some(line) = read_bounded_line(&mut reader)? {
        if line.complete {
            let text = std::str::from_utf8(&line.bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            validate_event(text, 1, journal_chain_seed())?;
        }
    }
    Ok(())
}

pub(crate) struct BoundedLine {
    pub(crate) bytes: Vec<u8>,
    pub(crate) consumed: usize,
    pub(crate) complete: bool,
}

pub(crate) fn read_bounded_line<R: BufRead>(
    reader: &mut R,
) -> Result<Option<BoundedLine>, JournalReadError> {
    let mut bytes = Vec::new();
    let mut consumed = 0;
    loop {
        let buffer = reader.fill_buf().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot read run journal: {error}"),
            )
        })?;
        if buffer.is_empty() {
            return Ok((!bytes.is_empty()).then_some(BoundedLine {
                bytes,
                consumed,
                complete: false,
            }));
        }
        let end = buffer.iter().position(|byte| *byte == b'\n');
        let take = end.unwrap_or(buffer.len());
        if bytes.len() + take > MAX_EVENT_LINE_BYTES {
            return Err(JournalReadError::new(
                "journal.record_too_large",
                format!(
                    "journal event exceeds the {MAX_EVENT_LINE_BYTES}-byte serialized line limit"
                ),
            ));
        }
        bytes.extend_from_slice(&buffer[..take]);
        let used = take + usize::from(end.is_some());
        reader.consume(used);
        consumed += used;
        if end.is_some() {
            if bytes.last() == Some(&b'\r') {
                return Err(JournalReadError::new(
                    "journal.noncanonical_line_ending",
                    "journal records must use the manifest-defined LF encoding",
                ));
            }
            return Ok(Some(BoundedLine {
                bytes,
                consumed,
                complete: true,
            }));
        }
    }
}

fn serve_connection(
    run: &DebugRun,
    stream: &mut TcpStream,
    port: u16,
    attach_token: &str,
) -> Result<(), String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| error.to_string())?;
    let request = match read_request(stream) {
        Ok(request) => request,
        // A socket that never sent a byte (browser preconnect, closed probe,
        // or a 3s idle timeout) gets no response bytes at all: writing a 400
        // here can be surfaced by the browser for a real navigation raced
        // onto the same reused socket. Partial data still earns its 400.
        Err(None) => return Ok(()),
        Err(Some(response)) => {
            write_response(stream, &response, false)?;
            return Ok(());
        }
    };
    let (response, head) = handle_request(run, &request, port, attach_token);
    write_response(stream, &response, head)
}

fn read_request(stream: &mut TcpStream) -> Result<Vec<u8>, Option<Response>> {
    let mut request = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let read = match stream.read(&mut buffer) {
            Ok(read) => read,
            // Nothing was ever sent: browser preconnect or an idle probe.
            Err(_) if request.is_empty() => return Err(None),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(Some(Response::error(
                    400,
                    "Bad Request",
                    "incomplete request",
                )));
            }
            Err(_) => {
                return Err(Some(Response::error(
                    400,
                    "Bad Request",
                    "could not read request",
                )));
            }
        };
        if read == 0 {
            if request.is_empty() {
                return Err(None);
            }
            return Err(Some(Response::error(
                400,
                "Bad Request",
                "incomplete request",
            )));
        }
        request.extend_from_slice(&buffer[..read]);
        if request.len() > MAX_REQUEST_BYTES {
            return Err(Some(Response::error(
                431,
                "Request Header Fields Too Large",
                "request headers exceed the server limit",
            )));
        }
        if request.windows(4).any(|window| window == b"\r\n\r\n")
            || request.windows(2).any(|window| window == b"\n\n")
        {
            return Ok(request);
        }
    }
}

struct Request<'a> {
    method: &'a str,
    target: &'a str,
    headers: Vec<(&'a str, &'a str)>,
}

fn parse_request(bytes: &[u8]) -> Result<Request<'_>, Response> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(Response::error(
            431,
            "Request Header Fields Too Large",
            "request headers exceed the server limit",
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Response::error(400, "Bad Request", "request is not valid UTF-8"))?;
    let header = text
        .split_once("\r\n\r\n")
        .map(|(head, _)| head)
        .or_else(|| text.split_once("\n\n").map(|(head, _)| head))
        .ok_or_else(|| Response::error(400, "Bad Request", "incomplete request headers"))?;
    let lines = header
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect::<Vec<_>>();
    if lines.is_empty() || lines.iter().any(|line| line.len() > MAX_REQUEST_LINE) {
        return Err(Response::error(
            431,
            "Request Header Fields Too Large",
            "a request line exceeds the server limit",
        ));
    }
    if lines.len() > MAX_HEADERS + 1 {
        return Err(Response::error(
            431,
            "Request Header Fields Too Large",
            "too many request headers",
        ));
    }
    let parts = lines[0].split_ascii_whitespace().collect::<Vec<_>>();
    if parts.len() != 3 || !matches!(parts[2], "HTTP/1.0" | "HTTP/1.1") {
        return Err(Response::error(400, "Bad Request", "invalid request line"));
    }
    let mut headers = Vec::new();
    for line in &lines[1..] {
        let Some((name, value)) = line.split_once(':') else {
            return Err(Response::error(
                400,
                "Bad Request",
                "invalid request header",
            ));
        };
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(Response::error(
                400,
                "Bad Request",
                "invalid request header name",
            ));
        }
        headers.push((name, value.trim()));
    }
    Ok(Request {
        method: parts[0],
        target: parts[1],
        headers,
    })
}

fn header<'a>(request: &'a Request<'a>, name: &str) -> Result<Option<&'a str>, Response> {
    let values = request
        .headers
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value)
        .collect::<Vec<_>>();
    if values.len() > 1 {
        return Err(Response::error(
            400,
            "Bad Request",
            "duplicate security-sensitive header",
        ));
    }
    Ok(values.first().copied())
}

fn handle_request(run: &DebugRun, bytes: &[u8], port: u16, attach_token: &str) -> (Response, bool) {
    let request = match parse_request(bytes) {
        Ok(request) => request,
        Err(response) => return (response, false),
    };
    let head = request.method == "HEAD";
    if !matches!(request.method, "GET" | "HEAD") {
        return (
            Response::error(405, "Method Not Allowed", "only GET and HEAD are supported")
                .with_header("Allow", "GET, HEAD"),
            false,
        );
    }
    if let Err(response) = validate_origin(&request, port) {
        return (response, head);
    }
    let lower_target = request.target.to_ascii_lowercase();
    if !request.target.starts_with('/')
        || request.target.contains('\\')
        || request.target.contains('\0')
        || lower_target.contains("%2e")
        || request.target.split(['/', '?']).any(|part| part == "..")
    {
        return (
            Response::error(400, "Bad Request", "invalid request target"),
            head,
        );
    }
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((request.target, ""));
    let Some(route) = authorized_route(path, attach_token) else {
        return (
            Response::error(403, "Forbidden", "debugger attach authorization required"),
            head,
        );
    };
    let response = match route {
        "" | "index.html" => {
            Response::ok("text/html; charset=utf-8", INDEX_HTML.as_bytes().to_vec())
        }
        "app.js" => Response::ok("text/javascript; charset=utf-8", APP_JS.as_bytes().to_vec()),
        "styles.css" => Response::ok("text/css; charset=utf-8", STYLES_CSS.as_bytes().to_vec()),
        "healthz" if query.is_empty() => Response::ok(
            "application/json; charset=utf-8",
            b"{\"status\":\"ok\",\"schema\":\"sema.debug/v1\"}".to_vec(),
        ),
        "api/manifest" if query.is_empty() => {
            Response::ok("application/json; charset=utf-8", run.manifest.clone())
        }
        "api/events" => match parse_events_query(query) {
            Ok((after, limit)) => match run.events_page(after, limit) {
                Ok(body) => Response::ok("application/json; charset=utf-8", body),
                Err(error) => Response::journal_error(&error),
            },
            Err(error) => Response::error(400, "Bad Request", &error),
        },
        "api/sources" if query.is_empty() => match run.source_index() {
            Ok(body) => Response::ok("application/json; charset=utf-8", body),
            Err(error) => Response::source_error(&error),
        },
        "api/source" => match parse_source_query(query) {
            Ok(source_id) => match run.source(source_id) {
                Ok(body) => Response::ok("application/json; charset=utf-8", body),
                Err(error) => Response::source_error(&error),
            },
            Err(error) => Response::error(400, "Bad Request", &error),
        },
        _ => Response::error(404, "Not Found", "route not found"),
    };
    (response, head)
}

fn authorized_route<'a>(path: &'a str, expected_token: &str) -> Option<&'a str> {
    let (presented_token, route) = path.strip_prefix('/')?.split_once('/')?;
    constant_time_eq(presented_token.as_bytes(), expected_token.as_bytes()).then_some(route)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    let compared = left.len().max(right.len());
    for index in 0..compared {
        difference |= usize::from(
            left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0),
        );
    }
    difference == 0
}

fn validate_origin(request: &Request<'_>, port: u16) -> Result<(), Response> {
    if header(request, "transfer-encoding")?.is_some() {
        return Err(Response::error(
            400,
            "Bad Request",
            "request bodies are not accepted",
        ));
    }
    if let Some(length) = header(request, "content-length")? {
        if length != "0" {
            return Err(Response::error(
                400,
                "Bad Request",
                "request bodies are not accepted",
            ));
        }
    }
    let Some(host) = header(request, "host")? else {
        return Err(Response::error(
            400,
            "Bad Request",
            "Host header is required",
        ));
    };
    let expected = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !expected.iter().any(|item| item.eq_ignore_ascii_case(host))
        && !(port == 80 && matches!(host, "127.0.0.1" | "localhost"))
    {
        return Err(Response::error(
            403,
            "Forbidden",
            "non-loopback Host rejected",
        ));
    }
    if let Some(origin) = header(request, "origin")? {
        if !format!("http://{host}").eq_ignore_ascii_case(origin) {
            return Err(Response::error(
                403,
                "Forbidden",
                "cross-origin request rejected",
            ));
        }
    }
    if let Some(site) = header(request, "sec-fetch-site")? {
        if !matches!(site, "same-origin" | "none") {
            return Err(Response::error(
                403,
                "Forbidden",
                "cross-site request rejected",
            ));
        }
    }
    Ok(())
}

fn parse_events_query(query: &str) -> Result<(u64, usize), String> {
    let mut after = 0;
    let mut limit = 250;
    let mut seen_after = false;
    let mut seen_limit = false;
    if query.is_empty() {
        return Ok((after, limit));
    }
    for item in query.split('&') {
        let Some((name, value)) = item.split_once('=') else {
            return Err("event query parameters must use name=value".into());
        };
        match name {
            "after" if !seen_after => {
                after = value
                    .parse()
                    .map_err(|_| "after must be a non-negative integer")?;
                seen_after = true;
            }
            "limit" if !seen_limit => {
                limit = value
                    .parse()
                    .map_err(|_| "limit must be a positive integer")?;
                seen_limit = true;
            }
            "after" | "limit" => return Err(format!("duplicate query parameter {name:?}")),
            _ => return Err(format!("unsupported query parameter {name:?}")),
        }
    }
    if !(1..=MAX_PAGE_EVENTS).contains(&limit) {
        return Err(format!("limit must be between 1 and {MAX_PAGE_EVENTS}"));
    }
    Ok((after, limit))
}

fn parse_source_query(query: &str) -> Result<&str, String> {
    let Some(source_id) = query.strip_prefix("id=") else {
        return Err("source query must contain exactly id=<source-id>".into());
    };
    if source_id.contains('&') || !valid_source_id(source_id) {
        return Err("source id must be a canonical snapshot identifier".into());
    }
    Ok(source_id)
}

struct Response {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
    headers: Vec<(&'static str, &'static str)>,
}

impl Response {
    fn ok(content_type: &'static str, body: Vec<u8>) -> Response {
        Response {
            status: 200,
            reason: "OK",
            content_type,
            body,
            headers: Vec::new(),
        }
    }

    fn error(status: u16, reason: &'static str, message: &str) -> Response {
        Response {
            status,
            reason,
            content_type: "application/json; charset=utf-8",
            body: format!("{{\"error\":\"{}\"}}", json::escape(message)).into_bytes(),
            headers: Vec::new(),
        }
    }

    fn journal_error(error: &JournalReadError) -> Response {
        Response {
            status: 409,
            reason: "Conflict",
            content_type: "application/json; charset=utf-8",
            body: format!(
                "{{\"error\":{{\"kind\":\"{}\",\"message\":\"{}\"}}}}",
                json::escape(error.kind),
                json::escape(&error.message),
            )
            .into_bytes(),
            headers: Vec::new(),
        }
    }

    fn source_error(error: &SourceReadError) -> Response {
        let (status, reason) = if matches!(error.kind, "source.unavailable" | "source.not_found") {
            (404, "Not Found")
        } else {
            (409, "Conflict")
        };
        Response {
            status,
            reason,
            content_type: "application/json; charset=utf-8",
            body: format!(
                "{{\"error\":{{\"kind\":\"{}\",\"message\":\"{}\"}}}}",
                json::escape(error.kind),
                json::escape(&error.message),
            )
            .into_bytes(),
            headers: Vec::new(),
        }
    }

    fn with_header(mut self, name: &'static str, value: &'static str) -> Response {
        self.headers.push((name, value));
        self
    }
}

fn response_bytes(response: &Response, head: bool) -> Vec<u8> {
    let mut bytes = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\nCross-Origin-Resource-Policy: same-origin\r\nPermissions-Policy: camera=(), microphone=(), geolocation=(), payment=()\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n",
        response.status,
        response.reason,
        response.content_type,
        response.body.len(),
    )
    .into_bytes();
    for (name, value) in &response.headers {
        bytes.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    bytes.extend_from_slice(b"\r\n");
    if !head {
        bytes.extend_from_slice(&response.body);
    }
    bytes
}

fn write_response(stream: &mut TcpStream, response: &Response, head: bool) -> Result<(), String> {
    stream
        .write_all(&response_bytes(response, head))
        .map_err(|error| format!("cannot write debug response: {error}"))
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::io::BufWriter;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use sema_core::parser;

    use super::*;
    use crate::journal::{Journal, JournalLevel, RunContext, MAX_EVENT_BODY_BYTES};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn manifest(id: &str) -> String {
        format!(
            "{{\"schema\":\"{MANIFEST_SCHEMA}\",\"event_schema\":\"{EVENT_SCHEMA}\",\"integrity\":{{\"schema\":\"{JOURNAL_INTEGRITY_SCHEMA}\",\"algorithm\":\"sha256\",\"chain\":\"required\",\"seed\":\"{JOURNAL_CHAIN_DOMAIN}\"}},\"run_id\":\"{id}\",\"project\":\"fixture\",\"started_at\":\"2026-07-10T00:00:00.000Z\",\"journal_path\":\"journal.jsonl\"}}"
        )
    }

    fn encode_hash(hash: [u8; 32]) -> String {
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn chain_line(line: &str, previous: [u8; 32]) -> (String, [u8; 32]) {
        let prefix = line.strip_suffix('}').unwrap();
        let hash = journal_chain_hash(&previous, prefix);
        (
            format!(
                "{prefix},\"prev\":\"{}\",\"hash\":\"{}\"}}",
                encode_hash(previous),
                encode_hash(hash),
            ),
            hash,
        )
    }

    fn chain_journal(source: &str) -> String {
        let mut previous = journal_chain_seed();
        let mut chained = String::with_capacity(source.len() + source.lines().count() * 150);
        for segment in source.split_inclusive('\n') {
            let complete = segment.ends_with('\n');
            let line = segment.strip_suffix('\n').unwrap_or(segment);
            let (event, hash) = chain_line(line, previous);
            previous = hash;
            chained.push_str(&event);
            if complete {
                chained.push('\n');
            }
        }
        chained
    }

    fn fixture(journal: &str) -> (PathBuf, DebugRun) {
        let id = format!("run-debug-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let run_dir = fixture_base().join(&id);
        let _ = fs::remove_dir_all(&run_dir);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("manifest.json"), manifest(&id)).unwrap();
        fs::write(run_dir.join("journal.jsonl"), chain_journal(journal)).unwrap();
        let run = DebugRun::open(&run_dir).unwrap();
        (run_dir, run)
    }

    fn streaming_fixture(event_count: u64, payload_bytes: usize) -> (PathBuf, DebugRun) {
        let id = format!("run-debug-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let run_dir = fixture_base().join(&id);
        let _ = fs::remove_dir_all(&run_dir);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("manifest.json"), manifest(&id)).unwrap();
        let mut journal = BufWriter::new(File::create(run_dir.join("journal.jsonl")).unwrap());
        let payload = "x".repeat(payload_bytes);
        let mut previous = journal_chain_seed();
        for seq in 1..=event_count {
            let event = format!(
                "{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"event-{seq}\",\"payload\":\"{payload}\"}}"
            );
            let (event, hash) = chain_line(&event, previous);
            previous = hash;
            writeln!(journal, "{event}").unwrap();
        }
        journal.flush().unwrap();
        drop(journal);
        let run = DebugRun::open(&run_dir).unwrap();
        (run_dir, run)
    }

    fn event(seq: u64, kind: &str) -> String {
        format!("{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"{kind}\"}}")
    }

    fn fixture_base() -> PathBuf {
        std::env::temp_dir().join(format!("sema-debug-web-tests-{}", std::process::id()))
    }

    fn audit_journal(payload: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-audit-producer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new(&root, "fixture", RunContext::default()).unwrap();
        journal.set_level(JournalLevel::Audit);
        journal.run_start("fixture", "test");
        journal.record("observation", &[("payload", payload.to_string())]);
        journal.finish("ok").unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        drop(journal);
        run_dir
    }

    fn snapshot_fixture(source: &str) -> (PathBuf, PathBuf, DebugRun) {
        snapshot_fixture_modules(vec![(
            "main".into(),
            source.into(),
            parser::parse(source).unwrap(),
        )])
    }

    fn snapshot_fixture_modules(
        modules: Vec<(String, String, sema_core::ast::Module)>,
    ) -> (PathBuf, PathBuf, DebugRun) {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-source-producer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let mut journal =
            Journal::new_with_sources(&root, "fixture", RunContext::default(), &modules).unwrap();
        journal.run_start("fixture", "test");
        journal.finish("ok").unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        drop(journal);
        let run = DebugRun::open(&run_dir).unwrap();
        (root, run_dir, run)
    }

    fn finish_interp(mut interp: crate::interp::Interp) -> (PathBuf, String) {
        interp.journal.finish("ok").unwrap();
        let run_dir = interp.journal.path.parent().unwrap().to_path_buf();
        drop(interp);
        let manifest = fs::read_to_string(run_dir.join("manifest.json")).unwrap();
        (run_dir, manifest)
    }

    fn loader_project(label: &str, config: Option<&str>, source: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-capture-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.sema"), source).unwrap();
        if let Some(config) = config {
            fs::write(root.join("sema.toml"), config).unwrap();
        }
        root
    }

    fn source_id(index: &[u8]) -> String {
        std::str::from_utf8(index)
            .unwrap()
            .split("\"source_id\":\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    }

    fn source_id_for_module(index: &[u8], module: &str) -> String {
        let index = std::str::from_utf8(index).unwrap();
        let module_marker = format!("\"module_id\":\"{module}\"");
        let module_offset = index.find(&module_marker).unwrap();
        let prefix = &index[..module_offset];
        prefix
            .rsplit("\"source_id\":\"")
            .next()
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    }

    fn request(method: &str, target: &str, extra: &str) -> Vec<u8> {
        format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:7777\r\n{extra}\r\n").into_bytes()
    }

    fn authorized(path: &str) -> String {
        format!("/{TOKEN}{path}")
    }

    #[test]
    fn validates_manifest_and_paginates_complete_events() {
        let first = event(1, "run.start");
        let second = event(2, "decision");
        let third = event(3, "run.end");
        let (run_dir, run) = fixture(&format!("{first}\n{second}\n{third}"));
        let page = String::from_utf8(run.events_page(0, 1).unwrap()).unwrap();
        assert!(page.contains("\"kind\":\"run.start\""));
        assert!(page.contains("\"next_after\":1"));
        assert!(page.contains("\"has_more\":true"));
        let error = run.events_page(1, 10).unwrap_err();
        assert_eq!(error.kind, "journal.truncated_record");

        OpenOptions::new()
            .append(true)
            .open(run_dir.join("journal.jsonl"))
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        let page = String::from_utf8(run.events_page(2, 10).unwrap()).unwrap();
        assert!(
            page.contains("\"kind\":\"run.end\""),
            "completed active line becomes visible"
        );
    }

    #[test]
    fn producer_maximum_body_remains_inspectable_with_a_verified_chain() {
        let body_overhead = "\"kind\":\"observation\",\"payload\":\"".len() + 1;
        let payload = "x".repeat(MAX_EVENT_BODY_BYTES - body_overhead);
        let run_dir = audit_journal(&payload);
        let lines = fs::read_to_string(run_dir.join("journal.jsonl")).unwrap();
        let longest = lines.lines().map(str::len).max().unwrap();
        assert!(longest > MAX_EVENT_BODY_BYTES);
        assert!(longest <= MAX_EVENT_LINE_BYTES);

        let run = DebugRun::open(&run_dir).unwrap();
        let page = String::from_utf8(run.events_page(0, 10).unwrap()).unwrap();
        assert!(page.contains("\"kind\":\"observation\""));
        assert!(page.contains("\"chain\":\"sha256_verified\""));
    }

    #[test]
    fn loader_snapshot_serves_original_source_without_reading_the_live_project() {
        let project = std::env::temp_dir().join(format!(
            "sema-debug-loader-source-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let source_path = project.join("src/main.sema");
        fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        let original = "def main():\n    return \"snapshot-original\"\n";
        fs::write(&source_path, original).unwrap();
        fs::write(
            project.join("sema.toml"),
            "[journal]\nsource_capture = true\n",
        )
        .unwrap();
        let mut interp = crate::interp::Interp::load(&project).unwrap();
        interp.journal.finish("ok").unwrap();
        let run_dir = interp.journal.path.parent().unwrap().to_path_buf();
        drop(interp);
        fs::write(
            &source_path,
            "def main():\n    return \"live-project-mutated\"\n",
        )
        .unwrap();

        let run = DebugRun::open(&run_dir).unwrap();
        let sources_target = authorized("/api/sources");
        let (response, _) = handle_request(&run, &request("GET", &sources_target, ""), 7777, TOKEN);
        assert_eq!(response.status, 200);
        assert!(response
            .body
            .windows(b"\"module_id\":\"main\"".len())
            .any(|part| part == b"\"module_id\":\"main\""));
        assert!(response
            .body
            .windows(b"\"kind\":\"def\",\"name\":\"main\"".len())
            .any(|part| part == b"\"kind\":\"def\",\"name\":\"main\""));
        assert!(!String::from_utf8_lossy(&response.body).contains(&project.display().to_string()));
        let id = source_id_for_module(&response.body, "main");
        let source_target = authorized(&format!("/api/source?id={id}"));
        let (response, _) = handle_request(&run, &request("GET", &source_target, ""), 7777, TOKEN);
        assert_eq!(response.status, 200);
        let body = String::from_utf8(response.body).unwrap();
        assert!(body.contains("snapshot-original"));
        assert!(!body.contains("live-project-mutated"));

        let bad = authorized("/api/source?id=../../etc/passwd");
        assert_eq!(
            handle_request(&run, &request("GET", &bad, ""), 7777, TOKEN)
                .0
                .status,
            400
        );
        assert_eq!(
            handle_request(&run, &request("GET", "/api/sources", ""), 7777, TOKEN)
                .0
                .status,
            403
        );
        drop(run);
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn source_capture_is_opt_in_debug_explicit_and_off_or_internal_disabled() {
        let source = "def main():\n    return \"ok\"\n";

        let ordinary = loader_project("ordinary", None, source);
        let (run_dir, manifest) = finish_interp(crate::interp::Interp::load(&ordinary).unwrap());
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(ordinary).unwrap();

        let configured = loader_project(
            "configured",
            Some("[journal]\nsource_capture = true\n"),
            source,
        );
        let (run_dir, manifest) = finish_interp(crate::interp::Interp::load(&configured).unwrap());
        assert!(manifest.contains("\"source_snapshot\""));
        assert!(manifest.contains("\"execution_provenance\""));
        assert!(run_dir.join(SOURCE_INDEX_PATH).is_file());
        let index = fs::read_to_string(run_dir.join(SOURCE_INDEX_PATH)).unwrap();
        assert!(index.contains("\"origin\":\"file\""));
        assert!(index.contains("\"origin\":\"stdlib\""));
        fs::remove_dir_all(configured).unwrap();

        // A DAP bootstrap gets NO implicit capture: the rejected revision
        // captured for every debugger session; re-landed policy is explicit
        // config/env opt-in only.
        let debug = loader_project("debug", None, source);
        let (run_dir, manifest) = finish_interp(
            crate::interp::Interp::load_for_debug(&debug, crate::dap::DebugBootstrap::default())
                .unwrap(),
        );
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(debug).unwrap();

        // ... while a debugger session under the explicit opt-in captures.
        let debug_opt_in = loader_project(
            "debug-opt-in",
            Some("[journal]\nsource_capture = true\n"),
            source,
        );
        let (run_dir, manifest) = finish_interp(
            crate::interp::Interp::load_for_debug(
                &debug_opt_in,
                crate::dap::DebugBootstrap::default(),
            )
            .unwrap(),
        );
        assert!(manifest.contains("\"source_snapshot\""));
        assert!(run_dir.join(SOURCE_INDEX_PATH).is_file());
        fs::remove_dir_all(debug_opt_in).unwrap();

        let off = loader_project(
            "off",
            Some("[journal]\nlevel = \"off\"\nsource_capture = true\n"),
            source,
        );
        let (run_dir, manifest) = finish_interp(
            crate::interp::Interp::load_for_debug(&off, crate::dap::DebugBootstrap::default())
                .unwrap(),
        );
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(off).unwrap();

        let internal = loader_project(
            "internal",
            Some("[journal]\nsource_capture = true\n"),
            source,
        );
        let parsed = parser::parse(source).unwrap();
        let (run_dir, manifest) = finish_interp(
            crate::interp::Interp::build_from_modules(
                &internal,
                "internal",
                vec![("main".into(), source.into(), parsed)],
            )
            .unwrap(),
        );
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(internal).unwrap();
    }

    #[test]
    fn internal_build_never_observes_snapshot_only_source_quota() {
        let source = format!(
            "#{}\ndef main():\n    return \"ok\"\n",
            "x".repeat(MAX_SNAPSHOT_SOURCE_BYTES as usize + 1)
        );
        let root = loader_project(
            "snapshot-quota-disabled",
            Some("[journal]\nsource_capture = true\n"),
            "def main():\n    return \"disk\"\n",
        );
        let parsed = parser::parse(&source).unwrap();
        let (run_dir, manifest) = finish_interp(
            crate::interp::Interp::build_from_modules(
                &root,
                "snapshot_quota_disabled",
                vec![("main".into(), source, parsed)],
            )
            .unwrap(),
        );
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepublication_load_failure_becomes_discoverable_integrity_valid_evidence() {
        let source = (0..=MAX_DECLARATIONS_PER_SOURCE)
            .map(|index| format!("value_{index} = {index}\n"))
            .collect::<String>();
        let root = loader_project(
            "failed-publication",
            Some("[journal]\nsource_capture = true\n"),
            &source,
        );
        let error = crate::interp::Interp::load(&root).err().unwrap();
        assert!(error.contains("declaration limit"), "{error}");

        let runs = root.join(".sema/runs");
        assert!(!fs::read_dir(&runs)
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with(".staging-")));
        let run_dir = latest_debug_run(&root).unwrap();
        let manifest = fs::read_to_string(run_dir.join("manifest.json")).unwrap();
        assert!(!manifest.contains("\"source_snapshot\""));
        assert!(!run_dir.join("sources").exists());
        let journal = fs::read_to_string(run_dir.join("journal.jsonl")).unwrap();
        assert!(journal.contains("\"kind\":\"load.error\""));
        assert!(journal.contains("\"stage\":\"run_publication\""));
        assert!(journal.contains("\"outcome\":\"load.error\""));

        let run = DebugRun::open(&run_dir).unwrap();
        let page = String::from_utf8(run.events_page(0, 20).unwrap()).unwrap();
        assert!(page.contains("\"kind\":\"load.error\""));
        assert!(page.contains("\"chain\":\"sha256_verified\""));
        drop(run);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_manifests_remain_valid_and_report_source_unavailable() {
        let (run_dir, run) = fixture(&format!("{}\n", event(1, "run.start")));
        assert_eq!(run.source_index().unwrap_err().kind, "source.unavailable");
        let target = authorized("/api/sources");
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 404);
        assert!(String::from_utf8(response.body)
            .unwrap()
            .contains("\"kind\":\"source.unavailable\""));
        drop(run);
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn rejects_snapshot_content_index_schema_path_size_and_symlink_tampering() {
        let (content_root, content_dir, content_run) =
            snapshot_fixture("def main():\n    return 1\n");
        let id = source_id(&content_run.source_index().unwrap());
        drop(content_run);
        let content_path = content_dir.join(format!("sources/{id}.sema"));
        let content = fs::read_to_string(&content_path).unwrap();
        fs::write(&content_path, content.replace("return 1", "return 2")).unwrap();
        let error = DebugRun::open(&content_dir).err().unwrap();
        assert!(error.contains("pinned SHA-256"), "{error}");
        fs::remove_dir_all(content_root).unwrap();

        let (index_root, index_dir, index_run) = snapshot_fixture("def main():\n    return 1\n");
        drop(index_run);
        let index_path = index_dir.join(SOURCE_INDEX_PATH);
        let index = fs::read_to_string(&index_path).unwrap();
        fs::write(
            &index_path,
            index.replace(SOURCE_SNAPSHOT_SCHEMA, "sema.source-snapshot/v0"),
        )
        .unwrap();
        repin_source_index(&index_dir);
        let error = DebugRun::open(&index_dir).err().unwrap();
        assert!(error.contains("unsupported schema"), "{error}");
        fs::remove_dir_all(index_root).unwrap();

        let (path_root, path_dir, path_run) = snapshot_fixture("def main():\n    return 1\n");
        drop(path_run);
        let manifest_path = path_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        fs::write(
            &manifest_path,
            manifest.replace(SOURCE_INDEX_PATH, "../outside/index.json"),
        )
        .unwrap();
        let error = DebugRun::open(&path_dir).err().unwrap();
        assert!(error.contains("unsupported path"), "{error}");
        fs::remove_dir_all(path_root).unwrap();

        let (size_root, size_dir, size_run) = snapshot_fixture("def main():\n    return 1\n");
        let id = source_id(&size_run.source_index().unwrap());
        drop(size_run);
        OpenOptions::new()
            .append(true)
            .open(size_dir.join(format!("sources/{id}.sema")))
            .unwrap()
            .write_all(b"#")
            .unwrap();
        let error = DebugRun::open(&size_dir).err().unwrap();
        assert!(error.contains("byte count"), "{error}");
        fs::remove_dir_all(size_root).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let (link_root, link_dir, link_run) = snapshot_fixture("def main():\n    return 1\n");
            let id = source_id(&link_run.source_index().unwrap());
            drop(link_run);
            let path = link_dir.join(format!("sources/{id}.sema"));
            let outside = link_root.join("outside.sema");
            fs::write(&outside, "secret").unwrap();
            fs::remove_file(&path).unwrap();
            symlink(&outside, &path).unwrap();
            let error = DebugRun::open(&link_dir).err().unwrap();
            assert!(
                error.contains("escapes") || error.contains("non-symlink"),
                "{error}"
            );
            fs::remove_dir_all(link_root).unwrap();
        }
    }

    #[test]
    fn authenticated_source_api_rejects_post_open_mutation() {
        let (root, run_dir, run) = snapshot_fixture("def main():\n    return 1\n");
        let id = source_id(&run.source_index().unwrap());
        let path = run_dir.join(format!("sources/{id}.sema"));
        let source = fs::read_to_string(&path).unwrap();
        fs::write(&path, source.replace("return 1", "return 2")).unwrap();
        let target = authorized(&format!("/api/source?id={id}"));
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 409);
        assert!(String::from_utf8(response.body)
            .unwrap()
            .contains("\"kind\":\"source.content_changed\""));
        drop(run);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repinned_index_cannot_change_domain_separated_source_identity() {
        let (root, run_dir, run) = snapshot_fixture("def main():\n    return 1\n");
        drop(run);
        let index_path = run_dir.join(SOURCE_INDEX_PATH);
        let index = fs::read_to_string(&index_path).unwrap();
        let mutated = index.replacen("\"module_id\":\"main\"", "\"module_id\":\"maim\"", 1);
        assert_ne!(mutated, index);
        fs::write(&index_path, mutated).unwrap();
        repin_source_index(&run_dir);
        let error = DebugRun::open(&run_dir).err().unwrap();
        assert!(error.contains("domain-separated"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn source_store_rejects_two_entries_aliasing_one_hardlinked_file() {
        let source = "def same():\n    return 1\n";
        let modules = ["first", "second"]
            .into_iter()
            .map(|module| {
                (
                    module.to_string(),
                    source.to_string(),
                    parser::parse(source).unwrap(),
                )
            })
            .collect();
        let (root, run_dir, run) = snapshot_fixture_modules(modules);
        let index = run.source_index().unwrap();
        let first = source_id_for_module(&index, "first");
        let second = source_id_for_module(&index, "second");
        drop(run);
        let first_path = run_dir.join(format!("sources/{first}.sema"));
        let second_path = run_dir.join(format!("sources/{second}.sema"));
        fs::remove_file(&second_path).unwrap();
        fs::hard_link(&first_path, &second_path).unwrap();
        let error = DebugRun::open(&run_dir).err().unwrap();
        assert!(error.contains("hardlink"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn provenance_rejects_digest_field_and_stdlib_classification_tampering() {
        for (label, mutate, expected) in [
            (
                "source-digest",
                mutate_provenance_source_digest as fn(&str) -> String,
                "source-set SHA-256",
            ),
            (
                "patch-digest",
                mutate_provenance_patch_digest,
                "patch-lineage SHA-256",
            ),
            (
                "extra-field",
                |manifest| {
                    manifest.replacen(
                        "\"source_fidelity\"",
                        "\"unexpected\":true,\"source_fidelity\"",
                        1,
                    )
                },
                "missing or unexpected fields",
            ),
            (
                "reason-drift",
                |manifest| {
                    manifest.replacen(
                        PARSER_VERSION_REASON,
                        "sema-core parser version is maybe unavailable",
                        1,
                    )
                },
                "unsupported reason",
            ),
            (
                "stdlib-omission",
                |manifest| {
                    manifest.replacen(
                        "\"embedded_module_ids\":[\"collections\",",
                        "\"embedded_module_ids\":[",
                        1,
                    )
                },
                "classification is incomplete",
            ),
            (
                "stdlib-extra",
                |manifest| {
                    manifest.replacen(
                        "\"embedded_module_ids\":[",
                        "\"embedded_module_ids\":[\"not_stdlib\",",
                        1,
                    )
                },
                "classification is absent or duplicated",
            ),
            (
                "stdlib-wrong-class",
                |manifest| {
                    manifest
                        .replacen(
                            "\"embedded_module_ids\":[\"collections\",",
                            "\"embedded_module_ids\":[",
                            1,
                        )
                        .replacen(
                            "\"shadowed_module_ids\":[]",
                            "\"shadowed_module_ids\":[\"collections\"]",
                            1,
                        )
                },
                "must carry the file origin",
            ),
        ] {
            let (root, run_dir, run) = snapshot_fixture("def main():\n    return 1\n");
            drop(run);
            let path = run_dir.join("manifest.json");
            let manifest = fs::read_to_string(&path).unwrap();
            let mutated = mutate(&manifest);
            assert_ne!(mutated, manifest, "{label} mutation did not apply");
            fs::write(path, mutated).unwrap();
            let error = DebugRun::open(&run_dir).err().unwrap();
            assert!(error.contains(expected), "{label}: {error}");
            fs::remove_dir_all(root).unwrap();
        }
    }

    fn mutate_provenance_source_digest(manifest: &str) -> String {
        mutate_provenance_digest(manifest, "\"source_set\"")
    }

    fn mutate_provenance_patch_digest(manifest: &str) -> String {
        mutate_provenance_digest(manifest, "\"patch_lineage\"")
    }

    fn mutate_provenance_digest(manifest: &str, section: &str) -> String {
        let mut manifest = manifest.to_string();
        let section = manifest.find(section).unwrap();
        let marker = "\"sha256\":\"";
        let digest = section + manifest[section..].find(marker).unwrap() + marker.len();
        let replacement = if &manifest[digest..digest + 1] == "0" {
            "1"
        } else {
            "0"
        };
        manifest.replace_range(digest..digest + 1, replacement);
        manifest
    }

    fn repin_source_index(run_dir: &Path) {
        let digest =
            crate::debug_snapshot::sha256_hex(&fs::read(run_dir.join(SOURCE_INDEX_PATH)).unwrap());
        let manifest_path = run_dir.join("manifest.json");
        let mut manifest = fs::read_to_string(&manifest_path).unwrap();
        let snapshot = manifest.find("\"source_snapshot\"").unwrap();
        let marker = "\"sha256\":\"";
        let start = snapshot + manifest[snapshot..].find(marker).unwrap() + marker.len();
        manifest.replace_range(start..start + 64, &digest);
        fs::write(manifest_path, manifest).unwrap();
    }

    #[test]
    fn reports_sequence_gaps_as_typed_api_conflicts() {
        let (run_dir, run) = fixture(&format!(
            "{}\n{}\n",
            event(1, "run.start"),
            event(3, "missing-two")
        ));
        let error = run.events_page(0, 10).unwrap_err();
        assert_eq!(error.kind, "journal.sequence_gap");

        let target = authorized("/api/events");
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 409);
        assert!(String::from_utf8(response.body)
            .unwrap()
            .contains("\"kind\":\"journal.sequence_gap\""));
        drop(run);
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn rejects_modified_audit_content_previous_links_and_hashes() {
        let content_dir = audit_journal("before");
        let content_path = content_dir.join("journal.jsonl");
        let content = fs::read_to_string(&content_path).unwrap();
        fs::write(&content_path, content.replacen("before", "mutate", 1)).unwrap();
        let content_run = DebugRun::open(&content_dir).unwrap();
        assert_eq!(
            content_run.events_page(0, 10).unwrap_err().kind,
            "journal.chain_hash_mismatch"
        );

        let previous_dir = audit_journal("stable");
        mutate_second_chain_digit(&previous_dir.join("journal.jsonl"), "\"prev\":\"");
        let previous_run = DebugRun::open(&previous_dir).unwrap();
        assert_eq!(
            previous_run.events_page(0, 10).unwrap_err().kind,
            "journal.chain_previous_mismatch"
        );

        let hash_dir = audit_journal("stable");
        mutate_second_chain_digit(&hash_dir.join("journal.jsonl"), "\"hash\":\"");
        let hash_run = DebugRun::open(&hash_dir).unwrap();
        assert_eq!(
            hash_run.events_page(0, 10).unwrap_err().kind,
            "journal.chain_hash_mismatch"
        );
    }

    #[test]
    fn manifest_required_chain_rejects_run_start_level_downgrade() {
        let run_dir = audit_journal("stable");
        let journal_path = run_dir.join("journal.jsonl");
        let content = fs::read_to_string(&journal_path).unwrap();
        let mut lines = content.lines().map(str::to_string).collect::<Vec<_>>();
        lines[0] = lines[0].replace("\"level\":\"audit\"", "\"level\":\"standard\"");
        let chain_marker = lines[0].rfind(",\"prev\":\"").unwrap();
        lines[0].truncate(chain_marker);
        lines[0].push('}');
        fs::write(&journal_path, lines.join("\n") + "\n").unwrap();

        let error = DebugRun::open(&run_dir).err().unwrap();
        assert!(error.contains("journal.chain_missing"), "{error}");

        let manifest_path = run_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        fs::write(
            &manifest_path,
            manifest.replace(JOURNAL_INTEGRITY_SCHEMA, "sema.journal-integrity/v0"),
        )
        .unwrap();
        let error = DebugRun::open(&run_dir).err().unwrap();
        assert!(
            error.contains("unsupported run manifest integrity"),
            "{error}"
        );
    }

    fn mutate_second_chain_digit(path: &Path, marker: &str) {
        let content = fs::read_to_string(path).unwrap();
        let mut lines = content.lines().map(str::to_string).collect::<Vec<_>>();
        let start = lines[1].rfind(marker).unwrap() + marker.len();
        let replacement = if lines[1].as_bytes()[start] == b'0' {
            "1"
        } else {
            "0"
        };
        lines[1].replace_range(start..start + 1, replacement);
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    #[test]
    fn sparse_checkpoints_tail_past_a_request_scan_cap() {
        let payload = "x".repeat(200 * 1024);
        let journal = (1..=7)
            .map(|seq| {
                format!(
                    "{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"event-{seq}\",\"payload\":\"{payload}\"}}"
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let (_, run) = fixture(&journal);
        let page = String::from_utf8(
            run.events_page_with_scan_limit(0, 6, 2 * 1024 * 1024)
                .unwrap(),
        )
        .unwrap();
        assert!(page.contains("\"next_after\":6"));
        assert!(run.journal.lock().unwrap().checkpoints.len() >= 2);
        let page =
            String::from_utf8(run.events_page_with_scan_limit(6, 1, 300 * 1024).unwrap()).unwrap();
        assert!(page.contains("\"kind\":\"event-7\""));
        assert!(page.contains("\"scan_truncated\":false"));
    }

    #[test]
    fn cached_checkpoint_rejects_same_length_earlier_prefix_mutation() {
        let payload = "x".repeat(200 * 1024);
        let journal = (1..=8)
            .map(|seq| {
                format!(
                    "{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"event-{seq}\",\"payload\":\"{payload}\"}}"
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let (run_dir, run) = fixture(&journal);
        assert!(fs::metadata(run_dir.join("journal.jsonl")).unwrap().len() > 1024 * 1024);
        run.events_page_with_scan_limit(0, 7, 2 * 1024 * 1024)
            .unwrap();
        assert!(run.journal.lock().unwrap().checkpoints.len() >= 2);

        std::thread::sleep(Duration::from_millis(2));
        let journal_path = run_dir.join("journal.jsonl");
        let mut content = fs::read(&journal_path).unwrap();
        let payload_byte = content.iter().position(|byte| *byte == b'x').unwrap();
        content[payload_byte] = b'y';
        let original_len = content.len();
        fs::write(&journal_path, content).unwrap();
        assert_eq!(
            fs::metadata(&journal_path).unwrap().len(),
            original_len as u64
        );

        let error = run.events_page(7, 1).unwrap_err();
        assert_eq!(error.kind, "journal.cached_prefix_changed");
        assert_eq!(run.journal.lock().unwrap().checkpoints.len(), 1);
    }

    #[test]
    fn independent_lagging_clients_progress_beyond_sixty_four_mib() {
        let (run_dir, run) = streaming_fixture(275, 245 * 1024);
        assert!(fs::metadata(run_dir.join("journal.jsonl")).unwrap().len() > MAX_SCAN_BYTES as u64);

        let cold = String::from_utf8(run.events_page(270, 1).unwrap()).unwrap();
        assert!(cold.contains("\"scan_truncated\":true"));
        assert!(!cold.contains("\"kind\":\"event-271\""));

        let resumed = String::from_utf8(run.events_page(270, 1).unwrap()).unwrap();
        assert!(resumed.contains("\"kind\":\"event-271\""));
        let independently_lagging = String::from_utf8(run.events_page(260, 1).unwrap()).unwrap();
        assert!(independently_lagging.contains("\"kind\":\"event-261\""));
        assert!(run.journal.lock().unwrap().checkpoints.len() <= MAX_CHECKPOINTS);

        drop(run);
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn generates_unpredictable_fixed_length_attach_tokens() {
        let first = new_attach_token().unwrap();
        let second = new_attach_token().unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    #[test]
    fn enforces_methods_origin_targets_queries_and_security_headers() {
        let (_, run) = fixture(&format!("{}\n", event(1, "run.start")));
        let target = authorized("/api/manifest");
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 200);
        let bytes = String::from_utf8(response_bytes(&response, false)).unwrap();
        assert!(bytes.contains("Content-Security-Policy: default-src 'none'"));
        assert!(bytes.contains("Cross-Origin-Resource-Policy: same-origin"));
        assert!(bytes.contains("Cache-Control: no-store"));
        assert!(
            !bytes.contains(TOKEN),
            "attach token never appears in a response"
        );

        for path in [
            "/",
            "/index.html",
            "/app.js",
            "/styles.css",
            "/healthz",
            "/api/manifest",
            "/api/events",
        ] {
            let (response, _) = handle_request(&run, &request("GET", path, ""), 7777, TOKEN);
            assert_eq!(response.status, 403, "unauthorized route {path}");
        }
        let wrong = format!("/{}/api/manifest", "f".repeat(TOKEN.len()));
        let (response, _) = handle_request(&run, &request("GET", &wrong, ""), 7777, TOKEN);
        assert_eq!(response.status, 403);
        for path in ["/", "/index.html", "/app.js", "/styles.css", "/healthz"] {
            let target = authorized(path);
            let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
            assert_eq!(response.status, 200, "authorized route {path}");
            assert!(!response
                .body
                .windows(TOKEN.len())
                .any(|part| part == TOKEN.as_bytes()));
        }

        let target = authorized("/api/events");
        let (response, _) = handle_request(&run, &request("POST", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 405);
        let (response, _) = handle_request(
            &run,
            &request("GET", &target, "Origin: https://evil.example\r\n"),
            7777,
            TOKEN,
        );
        assert_eq!(response.status, 403);
        let evil_host = b"GET /api/manifest HTTP/1.1\r\nHost: evil.example\r\n\r\n";
        let (response, _) = handle_request(&run, evil_host, 7777, TOKEN);
        assert_eq!(response.status, 403);
        let mismatched_origin = b"GET /api/manifest HTTP/1.1\r\nHost: localhost:7777\r\nOrigin: http://127.0.0.1:7777\r\n\r\n";
        let (response, _) = handle_request(&run, mismatched_origin, 7777, TOKEN);
        assert_eq!(response.status, 403);
        let (response, _) =
            handle_request(&run, &request("GET", "/%2e%2e/secret", ""), 7777, TOKEN);
        assert_eq!(response.status, 400);
        let target = authorized("/api/events?after=0&limit=1001");
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 400);
    }

    #[test]
    fn bounds_request_lines_event_lines_and_head_body() {
        let (_, run) = fixture(&format!("{}\n", event(1, "run.start")));
        let oversized = format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:7777\r\nX-Large: {}\r\n\r\n",
            "x".repeat(MAX_REQUEST_LINE + 1)
        );
        let (response, _) = handle_request(&run, oversized.as_bytes(), 7777, TOKEN);
        assert_eq!(response.status, 431);

        let target = authorized("/healthz");
        let (response, head) = handle_request(&run, &request("HEAD", &target, ""), 7777, TOKEN);
        assert!(head);
        let bytes = response_bytes(&response, true);
        let split = bytes
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        assert_eq!(bytes.len(), split + 4, "HEAD omits the response body");

        let oversized_event = format!(
            "{}\n{{\"seq\":2,\"ts\":2.0,\"kind\":\"large\",\"payload\":\"{}\"}}\n",
            event(1, "run.start"),
            "x".repeat(MAX_EVENT_LINE_BYTES)
        );
        let (_, oversized_run) = fixture(&oversized_event);
        assert_eq!(
            oversized_run.events_page(0, 10).unwrap_err().kind,
            "journal.record_too_large"
        );
        let deeply_nested = format!(
            "{}0{}",
            "[".repeat(MAX_JSON_DEPTH + 1),
            "]".repeat(MAX_JSON_DEPTH + 1)
        );
        assert!(validate_json_depth(&deeply_nested).is_err());
        assert!(validate_event(
            "{\"seq\":9007199254740992,\"ts\":1.0,\"kind\":\"bad\"}",
            1,
            journal_chain_seed(),
        )
        .is_err());
        assert!(validate_event(
            "{\"seq\":1,\"ts\":1e20,\"kind\":\"bad\"}",
            1,
            journal_chain_seed(),
        )
        .is_err());
    }

    #[test]
    fn rejects_schema_drift_and_symlinked_journals() {
        let (run_dir, _) = fixture(&format!("{}\n", event(1, "run.start")));
        let manifest_path = run_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        fs::write(
            &manifest_path,
            manifest.replace(MANIFEST_SCHEMA, "sema.run-manifest/v2"),
        )
        .unwrap();
        assert!(DebugRun::open(&run_dir).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            fs::write(&manifest_path, manifest).unwrap();
            let outside = run_dir.parent().unwrap().join("outside-journal.jsonl");
            fs::write(&outside, format!("{}\n", event(1, "secret"))).unwrap();
            fs::remove_file(run_dir.join("journal.jsonl")).unwrap();
            symlink(outside, run_dir.join("journal.jsonl")).unwrap();
            assert!(DebugRun::open(&run_dir).is_err());

            let (held_dir, held_run) = fixture(&format!("{}\n", event(1, "safe")));
            let held_path = held_dir.join("journal.jsonl");
            fs::rename(&held_path, held_dir.join("journal.original.jsonl")).unwrap();
            let replacement = held_dir.parent().unwrap().join("replacement-journal.jsonl");
            fs::write(&replacement, format!("{}\n", event(1, "secret"))).unwrap();
            symlink(replacement, &held_path).unwrap();
            let page = String::from_utf8(held_run.events_page(0, 10).unwrap()).unwrap();
            assert!(page.contains("\"kind\":\"safe\""));
            assert!(
                !page.contains("secret"),
                "server keeps the validated descriptor"
            );
        }
    }

    #[test]
    fn resolves_latest_interpreter_run_and_ignores_circuits() {
        let project = std::env::temp_dir().join(format!(
            "sema-debug-latest-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runs = project.join(".sema/runs");
        fs::create_dir_all(&runs).unwrap();
        let (first, _) = fixture(&format!("{}\n", event(1, "first")));
        let (second, _) = fixture(&format!("{}\n", event(1, "second")));
        let first = runs.join(first.file_name().unwrap());
        let second = runs.join(second.file_name().unwrap());
        fs::rename(fixture_base().join(first.file_name().unwrap()), &first).unwrap();
        fs::rename(fixture_base().join(second.file_name().unwrap()), &second).unwrap();
        let circuit = runs.join("circuit-ffffffff");
        fs::create_dir_all(&circuit).unwrap();
        fs::write(circuit.join("state.json"), "{}").unwrap();
        let incomplete = runs.join("run-zzzz-incomplete");
        fs::create_dir_all(&incomplete).unwrap();
        fs::write(incomplete.join("journal.jsonl"), "").unwrap();
        let staging = runs.join(".staging-run-zzzz-newer");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("manifest.json"), "not yet complete").unwrap();
        let expected = if first.file_name() > second.file_name() {
            first
        } else {
            second
        };
        assert_eq!(
            latest_debug_run(&project).unwrap(),
            fs::canonicalize(expected).unwrap()
        );
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn latest_run_rejects_symlinked_and_nonregular_candidates() {
        let project = std::env::temp_dir().join(format!(
            "sema-debug-latest-hostile-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runs = project.join(".sema/runs");
        fs::create_dir_all(&runs).unwrap();
        let malformed = runs.join("run-nonregular");
        fs::create_dir_all(malformed.join("manifest.json")).unwrap();
        fs::write(malformed.join("journal.jsonl"), "").unwrap();
        let error = latest_debug_run(&project).unwrap_err();
        assert!(error.contains("must be a regular file"), "{error}");
        fs::remove_dir_all(&malformed).unwrap();
        fs::write(runs.join("run-not-a-directory"), "not a run").unwrap();
        let error = latest_debug_run(&project).unwrap_err();
        assert!(error.contains("must be a real directory"), "{error}");
        fs::remove_file(runs.join("run-not-a-directory")).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let outside = project.parent().unwrap().join(format!(
                "sema-debug-latest-outside-{}",
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("manifest.json"), "{}").unwrap();
            fs::write(outside.join("journal.jsonl"), "").unwrap();
            symlink(&outside, runs.join("run-symlink")).unwrap();
            let error = latest_debug_run(&project).unwrap_err();
            assert!(error.contains("must not be a symlink"), "{error}");
            fs::remove_file(runs.join("run-symlink")).unwrap();

            fs::remove_dir_all(&project).unwrap();
            fs::create_dir_all(project.join(".sema")).unwrap();
            symlink(&outside, project.join(".sema/runs")).unwrap();
            let error = latest_debug_run(&project).unwrap_err();
            assert!(error.contains("must be a real directory"), "{error}");
            fs::remove_dir_all(outside).unwrap();
        }
        let _ = fs::remove_dir_all(project);
    }
}
