//! Loopback-only, read-only web inspector for one Sema run directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use crate::debug_snapshot::{
    ast_node_digest_fields, declaration_ast_digest_fields, parser_build_digest,
    patch_lineage_digest, source_set_digest, stable_ast_node_id, stable_declaration_node_id,
    stable_source_id, PatchMode, AST_NODE_DIGEST_DOMAIN, AST_NODE_ID_DOMAIN, AST_NODE_ID_PREFIX,
    AST_NODE_REASON, BASE_AST_REASON, DECLARATION_AST_DIGEST_DOMAIN, DECLARATION_AST_REASON,
    DECLARATION_NODE_ID_DOMAIN, DECLARATION_NODE_ID_PREFIX, EFFECTIVE_AST_MUTABLE_REASON,
    EFFECTIVE_AST_OVERLAY_REASON, EFFECTIVE_AST_STABLE_REASON, EXECUTION_PROVENANCE_SCHEMA,
    MAX_AST_NODES_PER_SOURCE, MAX_DECLARATIONS_PER_SOURCE, MAX_DECLARATION_NAME_CHARS,
    MAX_EXECUTION_PROVENANCE_BYTES, MAX_MODULE_ID_CHARS, MAX_PATCH_LINEAGE_IDS,
    MAX_PATCH_LINEAGE_ID_CHARS, MAX_PROVENANCE_PATCH_ID_BYTES, MAX_PROVENANCE_STDLIB_LABEL_BYTES,
    MAX_SNAPSHOT_AST_NODES, MAX_SNAPSHOT_DECLARATIONS, MAX_SNAPSHOT_INDEX_NODES,
    MAX_SNAPSHOT_SOURCES, MAX_SNAPSHOT_SOURCE_BYTES, MAX_SNAPSHOT_TOTAL_BYTES,
    MAX_SOURCE_INDEX_BYTES, PARSER_BUILD_DIGEST_DOMAIN, PARSER_VERSION_REASON,
    PATCH_LINEAGE_DIGEST_DOMAIN, PATCH_LIVE_REASON, PATCH_PERSISTENT_REASON, PATCH_STAGED_REASON,
    SOURCE_ID_PREFIX, SOURCE_INDEX_PATH, SOURCE_SET_DIGEST_DOMAIN, SOURCE_SNAPSHOT_SCHEMA,
};
#[cfg(test)]
use crate::journal::journal_chain_hash;
use crate::journal::{
    journal_chain_hash_reuse, journal_chain_seed, DEFAULT_RETENTION_DAYS, JOURNAL_CHAIN_DOMAIN,
    JOURNAL_INTEGRITY_SCHEMA, MAX_EVENT_LINE_BYTES, MAX_RUN_COMPLETION_BYTES, RUN_COMPLETION_PATH,
    RUN_COMPLETION_SCHEMA,
};
use crate::json;
use crate::observation::{
    validate_value as validate_observation, MAX_OBSERVATION_BATCH_RECORDS, OBSERVATION_PAGE_SCHEMA,
};
use crate::value::Value;

// Synced from the repository-level debugger bundle by
// `packaging/pypi/sync_runtime_assets.py`; crate-local copies keep sdists
// self-contained without changing the bytes served by the runtime.
const INDEX_HTML: &str = include_str!("../assets/debug-ui/index.html");
const APP_JS: &str = include_str!("../assets/debug-ui/dist/app.js");
const STYLES_CSS: &str = include_str!("../assets/debug-ui/styles.css");
const MANIFEST_SCHEMA: &str = "sema.run-manifest/v1";
const EVENT_SCHEMA: &str = "sema.journal-event/v0";
const API_SCHEMA: &str = "sema.debug.events/v1";
const LIFECYCLE_API_SCHEMA: &str = "sema.debug.lifecycle/v1";
const OBSERVATION_GRAPH_SCHEMA: &str = "sema.debug.observation-graph/v1";
const SOURCE_API_SCHEMA: &str = "sema.debug.source/v1";
/// `patch:` prefix plus the maximum patch lineage id length.
const MAX_ORIGIN_CHARS: usize = 6 + MAX_PATCH_LINEAGE_ID_CHARS;
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_REQUEST_LINE: usize = 4 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_REQUEST_WALL_TIME: Duration = Duration::from_secs(5);
const MAX_REQUEST_IDLE_TIME: Duration = Duration::from_secs(3);
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_JOURNAL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SCAN_BYTES: usize = 64 * 1024 * 1024;
const CHECKPOINT_STRIDE_BYTES: u64 = 1024 * 1024;
const MAX_CHECKPOINTS: usize = (MAX_JOURNAL_BYTES / CHECKPOINT_STRIDE_BYTES) as usize + 2;
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PAGE_EVENTS: usize = 1_000;
const MAX_LINKED_RUNS: usize = 64;
const MAX_LINKED_RUN_DEPTH: usize = 8;
const MAX_LINKED_RUN_SCAN: usize = 1_024;
const MAX_MERGED_OBSERVATIONS: usize = 10_000;
const MAX_MERGED_OBSERVATION_PAGES: usize = 256;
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
#[cfg(feature = "no-journal")]
pub fn debug_run_project(_project_dir: &Path, _port: u16) -> Result<(), String> {
    Err("JournalUnavailable: this Sema binary was compiled with no-journal".into())
}

#[cfg(not(feature = "no-journal"))]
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
                                if let Err(error) =
                                    serve_connection(&worker_run, &mut stream, port, &worker_token)
                                {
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
    let mut candidates = Vec::new();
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
        if name.is_some_and(|name| name.starts_with("run-")) {
            candidates.push(path);
        }
    }
    candidates.sort_by(|left, right| right.file_name().cmp(&left.file_name()));
    for path in candidates {
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect run candidate {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "run store entry must not be a symlink: {}",
                path.display()
            ));
        }
        if !metadata.is_dir() {
            return Err(format!(
                "run candidate must be a real directory: {}",
                path.display()
            ));
        }
        let resolved = fs::canonicalize(&path)
            .map_err(|error| format!("cannot resolve run candidate {}: {error}", path.display()))?;
        if resolved.parent() != Some(resolved_runs.as_path()) {
            return Err(format!(
                "run candidate escapes the run store: {}",
                resolved.display()
            ));
        }
        let completion_path = resolved.join(RUN_COMPLETION_PATH);
        let claims_completion = match fs::symlink_metadata(&completion_path) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(format!(
                    "cannot inspect run completion {}: {error}",
                    completion_path.display()
                ))
            }
        };
        let artifacts_complete = validate_run_artifacts(&resolved)?;
        if claims_completion && !artifacts_complete {
            return Err(format!(
                "newest claimed-complete run is missing its bound manifest or journal: {}",
                resolved.display()
            ));
        }
        if !claims_completion || !artifacts_complete {
            continue;
        }
        DebugRun::open(&resolved)?.require_completion()?;
        return Ok(resolved);
    }
    Err(format!(
        "no completed interpreter runs found under {}",
        runs.display()
    ))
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
    run_dir: PathBuf,
    run_id: String,
    manifest: Vec<u8>,
    journal: Mutex<JournalState>,
    completion: Mutex<Option<RunCompletion>>,
    sources: Option<SourceStore>,
    /// Cross-process correlation identity from the run manifest: present iff
    /// this run is an isolated child whose parent declared the child's typed
    /// member node before spawning it. Every observation event in this run's
    /// journal must carry exactly this stamp.
    parent_linkage: Option<ParentLinkage>,
}

#[derive(Clone)]
struct RunCompletion {
    status: String,
    outcome: Option<String>,
    finished_at: Option<String>,
    journal_level: String,
    replayable: bool,
    retention_days: u32,
    journal_bytes: u64,
    journal_sha256: String,
    journal_events: u64,
    journal_final_hash: String,
    completion_bytes: u64,
    completion_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JournalAnchorMaterial {
    pub(crate) run_id: String,
    pub(crate) project: String,
    pub(crate) started_at: String,
    pub(crate) status: String,
    pub(crate) outcome: Option<String>,
    pub(crate) finished_at: Option<String>,
    pub(crate) journal_level: String,
    pub(crate) retention_days: u32,
    pub(crate) manifest_bytes: u64,
    pub(crate) manifest_sha256: String,
    pub(crate) journal_bytes: u64,
    pub(crate) journal_sha256: String,
    pub(crate) journal_events: u64,
    pub(crate) journal_final_hash: String,
    pub(crate) completion_bytes: u64,
    pub(crate) completion_sha256: String,
}

pub(crate) fn validated_journal_anchor_material(
    run_dir: &Path,
) -> Result<JournalAnchorMaterial, String> {
    let run = DebugRun::open(run_dir)?;
    let Some((completion, _summary)) = run.load_completion_with_scan(|_, _| Ok(()))? else {
        return Err("journal.incomplete: run has no verified terminal completion seal".to_string());
    };
    run.verify_completion_artifact(&completion)?;
    let manifest = json::parse(
        std::str::from_utf8(&run.manifest)
            .map_err(|_| "run manifest is not valid UTF-8".to_string())?,
    )
    .map_err(|error| format!("invalid run manifest JSON: {error}"))?;
    Ok(JournalAnchorMaterial {
        run_id: run.run_id.clone(),
        project: bounded_string(&manifest, "project", 512)?,
        started_at: bounded_string(&manifest, "started_at", 512)?,
        status: completion.status,
        outcome: completion.outcome,
        finished_at: completion.finished_at,
        journal_level: completion.journal_level,
        retention_days: completion.retention_days,
        manifest_bytes: run.manifest.len() as u64,
        manifest_sha256: hex_sha256(&Sha256::digest(&run.manifest)),
        journal_bytes: completion.journal_bytes,
        journal_sha256: completion.journal_sha256,
        journal_events: completion.journal_events,
        journal_final_hash: completion.journal_final_hash,
        completion_bytes: completion.completion_bytes,
        completion_sha256: completion.completion_sha256,
    })
}

pub(crate) struct JournalSummary {
    pub(crate) events: u64,
    pub(crate) retention_days: u32,
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
    pub(crate) final_hash: [u8; 32],
    first_kind: Option<String>,
    first_level: Option<String>,
    last_kind: Option<String>,
    last_outcome: Option<String>,
    last_time: Option<String>,
    last_run_id: Option<String>,
    last_events: Option<u64>,
}

#[derive(Clone)]
struct JournalCursor {
    seq: u64,
    observation_cursor: u64,
    offset: u64,
    chain_hash: [u8; 32],
    prefix_digest: Sha256,
}

impl Default for JournalCursor {
    fn default() -> JournalCursor {
        JournalCursor {
            seq: 0,
            observation_cursor: 0,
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
    changed_seconds: i64,
    #[cfg(unix)]
    changed_nanoseconds: i64,
    #[cfg(any(unix, windows))]
    device: u64,
    #[cfg(any(unix, windows))]
    inode: u64,
    #[cfg(windows)]
    identity_known: bool,
    #[cfg(windows)]
    reparse_point: bool,
}

impl FileStamp {
    fn from_metadata(metadata: &Metadata) -> FileStamp {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(windows)]
        use std::os::windows::fs::MetadataExt;

        #[cfg(windows)]
        let volume = metadata.volume_serial_number();
        #[cfg(windows)]
        let index = metadata.file_index();

        FileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            changed_seconds: metadata.ctime(),
            #[cfg(unix)]
            changed_nanoseconds: metadata.ctime_nsec(),
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            #[cfg(windows)]
            device: volume.unwrap_or_default() as u64,
            #[cfg(windows)]
            inode: index.unwrap_or_default(),
            #[cfg(windows)]
            identity_known: volume.is_some() && index.is_some(),
            #[cfg(windows)]
            reparse_point: metadata.file_attributes() & 0x400 != 0,
        }
    }

    fn same_identity(self, other: FileStamp) -> bool {
        #[cfg(unix)]
        {
            self.device == other.device && self.inode == other.inode
        }
        #[cfg(windows)]
        {
            self.identity_known
                && other.identity_known
                && !self.reparse_point
                && !other.reparse_point
                && self.device == other.device
                && self.inode == other.inode
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }

    #[cfg(unix)]
    fn same_immutable_content(self, other: FileStamp) -> bool {
        self.same_identity(other)
            && self.len == other.len
            && self.modified.is_some()
            && self.modified == other.modified
            && self.changed_seconds == other.changed_seconds
            && self.changed_nanoseconds == other.changed_nanoseconds
    }
}

fn journal_path_stamp(run_dir: &Path) -> Result<FileStamp, JournalReadError> {
    let path = run_dir.join("journal.jsonl");
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        JournalReadError::new(
            "journal.io_error",
            format!("cannot inspect named run journal: {error}"),
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(JournalReadError::new(
            "journal.file_replaced",
            "the named run journal is no longer a regular non-symlink file",
        ));
    }
    Ok(FileStamp::from_metadata(&metadata))
}

#[cfg(any(unix, windows))]
fn require_file_identity_support() -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn require_file_identity_support() -> Result<(), String> {
    Err("debug evidence requires stable operating-system file identity support".into())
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
    sealed_cache: Option<SealedJournalCache>,
    #[cfg(test)]
    completion_scans: usize,
    #[cfg(test)]
    cached_pages: usize,
    #[cfg(test)]
    full_digest_scans: usize,
}

#[derive(Clone, Copy)]
struct SealedJournalCache {
    stamp: FileStamp,
    events: u64,
    bytes: u64,
}

struct SourceStore {
    index: Mutex<VerifiedSourceFile>,
    sources: BTreeMap<String, SourceArtifact>,
    node_sources: BTreeMap<String, String>,
}

struct SourceArtifact {
    module_id: String,
    digest_hex: String,
    origin_label: String,
    file: Mutex<VerifiedSourceFile>,
}

struct StoredDeclaration {
    node_id: String,
    kind: String,
    name: String,
    start: usize,
    end: usize,
}

struct StoredAstNode {
    node_id: String,
    parent_id: String,
    kind: String,
    start: usize,
    end: usize,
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
        Self::open_inner(run_dir, true)
    }

    /// Replay performs completion validation and projection in one streaming
    /// pass, so opening must not eagerly consume the sealed journal first.
    /// Manifest, path, source, and initial-event validation remain identical.
    pub(crate) fn open_for_replay(run_dir: &Path) -> Result<DebugRun, String> {
        Self::open_inner(run_dir, false)
    }

    fn open_inner(run_dir: &Path, validate_completion: bool) -> Result<DebugRun, String> {
        require_file_identity_support()?;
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
        let parent_linkage = parse_parent_linkage(&parsed)?;
        let run_id = bounded_string(&parsed, "run_id", 512)?;
        let journal_level = bounded_string(&parsed, "journal_level", 16)?;
        if !matches!(
            journal_level.as_str(),
            "off" | "minimal" | "standard" | "audit"
        ) {
            return Err("run manifest has an unsupported journal level".into());
        }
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
        let run = DebugRun {
            run_dir,
            run_id,
            manifest,
            journal: Mutex::new(JournalState {
                file: journal,
                checkpoints: vec![JournalCursor::default()],
                stamp,
                sealed_cache: None,
                #[cfg(test)]
                completion_scans: 0,
                #[cfg(test)]
                cached_pages: 0,
                #[cfg(test)]
                full_digest_scans: 0,
            }),
            completion: Mutex::new(None),
            sources,
            parent_linkage,
        };
        if validate_completion
            && run
                .run_dir
                .join(RUN_COMPLETION_PATH)
                .try_exists()
                .map_err(|error| format!("cannot inspect run completion: {error}"))?
        {
            run.require_completion()?;
        }
        Ok(run)
    }

    /// The exact validated manifest bytes this run was opened with.
    pub(crate) fn manifest_bytes(&self) -> &[u8] {
        &self.manifest
    }

    #[cfg(test)]
    fn sealed_cache_counts(&self) -> (usize, usize, usize) {
        let journal = self.journal.lock().unwrap();
        (
            journal.completion_scans,
            journal.cached_pages,
            journal.checkpoints.len(),
        )
    }

    pub(crate) fn require_completion(&self) -> Result<(), String> {
        if self.refresh_completion()?.is_none() {
            return Err(
                "journal.incomplete: run has no verified terminal completion seal".to_string(),
            );
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn require_replayable_completion(&self) -> Result<(), String> {
        self.require_completion()?;
        let completion = self
            .completion
            .lock()
            .map_err(|_| "run completion lock is poisoned")?;
        if completion.as_ref().is_some_and(|value| !value.replayable) {
            return Err(format!(
                "JournalUnavailable: {} journal evidence has no terminal replay boundary",
                completion.as_ref().unwrap().journal_level
            ));
        }
        Ok(())
    }

    /// Validate a terminal replayable completion seal and stream its journal
    /// projection through the same pass. This is the replay-only equivalent
    /// of `require_replayable_completion` followed by `scan_events`, without
    /// reading and parsing every event twice.
    pub(crate) fn scan_replayable_events(
        &self,
        visit: impl FnMut(&ValidatedEvent, &str) -> Result<(), String>,
    ) -> Result<JournalSummary, String> {
        let Some((completion, summary)) = self.load_completion_with_scan(visit)? else {
            return Err(
                "journal.incomplete: run has no verified terminal completion seal".to_string(),
            );
        };
        if !completion.replayable {
            return Err(format!(
                "JournalUnavailable: {} journal evidence has no terminal replay boundary",
                completion.journal_level
            ));
        }
        // The completion bytes were read before the journal. Re-open them
        // after the pass so a concurrent replacement cannot bless evidence.
        self.verify_completion_artifact(&completion)?;
        *self
            .completion
            .lock()
            .map_err(|_| "run completion lock is poisoned")? = Some(completion);
        Ok(summary)
    }

    fn verified_completion(&self) -> Result<Option<RunCompletion>, String> {
        let completion = self
            .completion
            .lock()
            .map_err(|_| "run completion lock is poisoned")?
            .clone();
        if let Some(value) = &completion {
            self.verify_completion_artifact(value)?;
        }
        Ok(completion)
    }

    fn refresh_completion(&self) -> Result<Option<RunCompletion>, String> {
        if let Some(completion) = self.verified_completion()? {
            return Ok(Some(completion));
        }
        let Some(completion) = self.load_completion()? else {
            return Ok(None);
        };
        *self
            .completion
            .lock()
            .map_err(|_| "run completion lock is poisoned")? = Some(completion.clone());
        Ok(Some(completion))
    }

    fn verify_completion_artifact(&self, completion: &RunCompletion) -> Result<(), String> {
        let mut file = open_fixed_file(
            &self.run_dir,
            RUN_COMPLETION_PATH,
            MAX_RUN_COMPLETION_BYTES,
            "run completion",
        )?;
        let bytes = read_fixed_file(&mut file, MAX_RUN_COMPLETION_BYTES, "run completion")?;
        if bytes.len() as u64 != completion.completion_bytes
            || hex_sha256(&Sha256::digest(&bytes)) != completion.completion_sha256
        {
            return Err("run completion changed after it was verified".into());
        }
        Ok(())
    }

    fn load_completion(&self) -> Result<Option<RunCompletion>, String> {
        self.load_completion_with_scan(|_, _| Ok(()))
            .map(|loaded| loaded.map(|(completion, _)| completion))
    }

    fn load_completion_with_scan(
        &self,
        visit: impl FnMut(&ValidatedEvent, &str) -> Result<(), String>,
    ) -> Result<Option<(RunCompletion, JournalSummary)>, String> {
        let path = self.run_dir.join(RUN_COMPLETION_PATH);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("cannot inspect run completion: {error}")),
            Ok(_) => {}
        }
        let mut file = open_fixed_file(
            &self.run_dir,
            RUN_COMPLETION_PATH,
            MAX_RUN_COMPLETION_BYTES,
            "run completion",
        )?;
        let bytes = read_fixed_file(&mut file, MAX_RUN_COMPLETION_BYTES, "run completion")?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| "run completion is not valid UTF-8".to_string())?;
        validate_json_depth(text)?;
        let parsed =
            json::parse(text).map_err(|error| format!("invalid run completion JSON: {error}"))?;
        require_object_fields(
            &parsed,
            &[
                "schema",
                "run_id",
                "status",
                "outcome",
                "journal_level",
                "finished_at",
                "manifest",
                "journal",
            ],
            "run completion",
        )?;
        require_string(&parsed, "schema", RUN_COMPLETION_SCHEMA)?;
        let manifest_text = std::str::from_utf8(&self.manifest)
            .map_err(|_| "run manifest is not valid UTF-8".to_string())?;
        let manifest = json::parse(manifest_text)
            .map_err(|error| format!("invalid run manifest JSON: {error}"))?;
        let run_id = bounded_string(&manifest, "run_id", 512)?;
        if bounded_string(&parsed, "run_id", 512)? != run_id {
            return Err("run completion belongs to a different run".into());
        }
        let status = bounded_string(&parsed, "status", 32)?;
        let outcome = nullable_bounded_string(&parsed, "outcome", 512)?;
        let finished_at = nullable_bounded_string(&parsed, "finished_at", 128)?;
        let journal_level = bounded_string(&parsed, "journal_level", 16)?;
        if !matches!(
            journal_level.as_str(),
            "off" | "minimal" | "standard" | "audit"
        ) {
            return Err("run completion has an unsupported journal level".into());
        }
        let manifest_level = bounded_string(&manifest, "journal_level", 16)?;
        if manifest_level != journal_level {
            return Err("run completion journal level does not match the manifest".into());
        }
        let manifest_pin = object_field(&parsed, "manifest")?;
        require_object_fields(
            &manifest_pin,
            &["path", "bytes", "sha256"],
            "run completion manifest pin",
        )?;
        require_string(&manifest_pin, "path", "manifest.json")?;
        let expected_manifest_bytes = unsigned_field(&manifest_pin, "bytes")?;
        let expected_manifest_sha = digest_field(&manifest_pin, "sha256")?;
        if expected_manifest_bytes != self.manifest.len() as u64
            || expected_manifest_sha != hex_sha256(&Sha256::digest(&self.manifest))
        {
            return Err("run completion manifest pin does not match the manifest".into());
        }
        let journal_pin = object_field(&parsed, "journal")?;
        require_object_fields(
            &journal_pin,
            &["path", "bytes", "sha256", "events", "final_hash"],
            "run completion journal pin",
        )?;
        require_string(&journal_pin, "path", "journal.jsonl")?;
        let expected_bytes = unsigned_field(&journal_pin, "bytes")?;
        let expected_sha = digest_field(&journal_pin, "sha256")?;
        let expected_events = unsigned_field(&journal_pin, "events")?;
        let expected_hash = digest_field(&journal_pin, "final_hash")?;
        let replayable = matches!(journal_level.as_str(), "standard" | "audit");
        let mut completion = RunCompletion {
            status: status.clone(),
            outcome: outcome.clone(),
            finished_at: finished_at.clone(),
            journal_level: journal_level.clone(),
            replayable,
            retention_days: DEFAULT_RETENTION_DAYS,
            journal_bytes: expected_bytes,
            journal_sha256: expected_sha.clone(),
            journal_events: expected_events,
            journal_final_hash: expected_hash.clone(),
            completion_bytes: bytes.len() as u64,
            completion_sha256: hex_sha256(&Sha256::digest(&bytes)),
        };
        let summary = self
            .scan_events_with_completion(visit, Some(&completion))
            .map_err(|error| error.to_string())?;
        completion.retention_days = summary.retention_days;
        if replayable {
            let outcome = outcome
                .as_deref()
                .ok_or_else(|| "terminal run completion has no outcome".to_string())?;
            let finished_at = finished_at
                .as_deref()
                .ok_or_else(|| "terminal run completion has no finish time".to_string())?;
            if completion_status(outcome)? != status {
                return Err("run completion status does not match its outcome".into());
            }
            if summary.first_kind.as_deref() != Some("run.start") {
                return Err("terminal run journal is missing its run.start boundary".into());
            }
            if summary.first_level.as_deref() != Some(journal_level.as_str()) {
                return Err("run.start journal level does not match the manifest".into());
            }
            if summary.last_kind.as_deref() != Some("run.end")
                || summary.last_outcome.as_deref() != Some(outcome)
                || summary.last_time.as_deref() != Some(finished_at)
                || summary.last_run_id.as_deref() != Some(run_id.as_str())
                || summary.last_events.and_then(|value| value.checked_add(1))
                    != Some(summary.events)
            {
                return Err("terminal run boundary does not match the completion seal".into());
            }
        } else {
            if status != "unrecorded" || outcome.is_some() || finished_at.is_some() {
                return Err("low-detail completion must not assert an unrecorded outcome".into());
            }
            if summary.first_kind.as_deref() == Some("run.start")
                || summary.last_kind.as_deref() == Some("run.end")
            {
                return Err("non-standard journal contains an unexpected run boundary".into());
            }
        }
        Ok(Some((completion, summary)))
    }

    fn lifecycle_bytes(&self) -> Result<Vec<u8>, String> {
        let manifest = json::parse(
            std::str::from_utf8(&self.manifest)
                .map_err(|_| "run manifest is not valid UTF-8".to_string())?,
        )
        .map_err(|error| format!("invalid run manifest JSON: {error}"))?;
        let journal_level = bounded_string(&manifest, "journal_level", 16)?;
        match self.require_completion() {
            Ok(()) => {
                self.scan_events(|_, _| Ok(()))
                    .map_err(|error| error.to_string())?;
                let completion = self
                    .completion
                    .lock()
                    .map_err(|_| "run completion lock is poisoned")?
                    .clone()
                    .ok_or_else(|| "verified run completion disappeared".to_string())?;
                let outcome = completion
                    .outcome
                    .as_ref()
                    .map_or_else(|| "null".to_string(), |value| format!("\"{}\"", json::escape(value)));
                let finished_at = completion
                    .finished_at
                    .as_ref()
                    .map_or_else(|| "null".to_string(), |value| format!("\"{}\"", json::escape(value)));
                Ok(format!(
                    "{{\"schema\":\"{LIFECYCLE_API_SCHEMA}\",\"state\":\"terminal\",\"evidence\":\"sealed_complete\",\"status\":\"{}\",\"outcome\":{outcome},\"finished_at\":{finished_at},\"journal_level\":\"{}\",\"replayable\":{}}}",
                    json::escape(&completion.status),
                    json::escape(&completion.journal_level),
                    completion.replayable,
                )
                .into_bytes())
            }
            Err(error) if error.starts_with("journal.incomplete:") => Ok(format!(
                "{{\"schema\":\"{LIFECYCLE_API_SCHEMA}\",\"state\":\"unsealed\",\"evidence\":\"partial_prefix_only\",\"journal_level\":\"{}\",\"replayable\":false}}",
                json::escape(&journal_level),
            )
            .into_bytes()),
            Err(error) => Err(error),
        }
    }

    /// Sequentially validate every journal record from the chain seed and
    /// hand each validated event to `visit`. Enforces the same byte, line,
    /// identity, sequence, and SHA-256 chain rules as the events API; a
    /// missing terminal newline is a typed failure because replay evidence
    /// requires a completely written journal. Returns the final sequence
    /// fully validated summary.
    pub(crate) fn scan_events(
        &self,
        visit: impl FnMut(&ValidatedEvent, &str) -> Result<(), String>,
    ) -> Result<JournalSummary, JournalReadError> {
        let completion = self
            .refresh_completion()
            .map_err(|message| JournalReadError::new("journal.completion_changed", message))?;
        self.scan_events_with_completion(visit, completion.as_ref())
    }

    fn scan_events_with_completion(
        &self,
        visit: impl FnMut(&ValidatedEvent, &str) -> Result<(), String>,
        completion: Option<&RunCompletion>,
    ) -> Result<JournalSummary, JournalReadError> {
        let mut journal = self.journal.lock().map_err(|_| {
            JournalReadError::new("journal.unavailable", "debug journal lock is poisoned")
        })?;
        self.scan_events_locked(&mut journal, visit, completion)
    }

    fn scan_events_locked(
        &self,
        journal: &mut JournalState,
        mut visit: impl FnMut(&ValidatedEvent, &str) -> Result<(), String>,
        completion: Option<&RunCompletion>,
    ) -> Result<JournalSummary, JournalReadError> {
        #[cfg(test)]
        if completion.is_some() {
            journal.completion_scans += 1;
        }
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
        let named_stamp = journal_path_stamp(&self.run_dir)?;
        if !current_stamp.same_identity(named_stamp) {
            return Err(JournalReadError::new(
                "journal.file_replaced",
                "the named journal no longer identifies the validated open file",
            ));
        }
        if let Some(seal) = completion {
            if current_stamp.len != seal.journal_bytes {
                return Err(JournalReadError::new(
                    "journal.completed_file_changed",
                    format!(
                        "sealed journal length changed from {} to {} bytes",
                        seal.journal_bytes, current_stamp.len
                    ),
                ));
            }
        }
        journal.file.seek(SeekFrom::Start(0)).map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot seek run journal: {error}"),
            )
        })?;
        let read_limit = completion
            .map_or(MAX_JOURNAL_BYTES, |seal| seal.journal_bytes)
            .checked_add(1)
            .ok_or_else(|| {
                JournalReadError::new("journal.size_overflow", "journal read limit overflowed")
            })?;
        let mut reader = BufReader::new((&mut journal.file).take(read_limit));
        let mut chain = journal_chain_seed();
        let mut seq = 0_u64;
        let mut observation_cursor = 0_u64;
        let mut bytes = 0_u64;
        let mut digest = Sha256::new();
        let mut sealed_checkpoints = vec![JournalCursor::default()];
        let mut first_kind = None;
        let mut first_level = None;
        let mut retention_days = DEFAULT_RETENTION_DAYS;
        let mut last_event = None;
        let mut line_bytes = Vec::with_capacity(512);
        let mut chain_scratch = Vec::with_capacity(512);
        while let Some(line) = read_bounded_line_into(&mut reader, &mut line_bytes)? {
            if !line.complete {
                return Err(JournalReadError::new(
                    "journal.truncated_record",
                    "replay evidence requires a complete newline-terminated journal",
                ));
            }
            let text = std::str::from_utf8(&line_bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            let expected = seq.checked_add(1).ok_or_else(|| {
                JournalReadError::new("journal.sequence_overflow", "journal sequence overflowed")
            })?;
            let event = validate_event_reuse(text, expected, chain, &mut chain_scratch)?;
            chain = event.chain_hash;
            seq = event.seq;
            bytes = bytes.checked_add(line.consumed as u64).ok_or_else(|| {
                JournalReadError::new("journal.size_overflow", "journal byte count overflowed")
            })?;
            digest.update(&line_bytes);
            digest.update(b"\n");
            observation_cursor = self.validate_observation_event(&event, observation_cursor)?;
            if completion.is_some()
                && bytes.saturating_sub(
                    sealed_checkpoints
                        .last()
                        .map_or(0, |checkpoint| checkpoint.offset),
                ) >= CHECKPOINT_STRIDE_BYTES
                && sealed_checkpoints.len() < MAX_CHECKPOINTS
            {
                sealed_checkpoints.push(JournalCursor {
                    seq,
                    observation_cursor,
                    offset: bytes,
                    chain_hash: chain,
                    prefix_digest: digest.clone(),
                });
            }
            if first_kind.is_none() {
                let kind = event_string(&event.fields, "kind")?;
                if kind == "run.start" {
                    retention_days = match optional_event_u64(&event.fields, "retention_days")? {
                        Some(days @ 1..=36_500) => days as u32,
                        Some(_) => {
                            return Err(JournalReadError::new(
                                "journal.invalid_event",
                                "run retention must be between 1 and 36500 days",
                            ))
                        }
                        None => DEFAULT_RETENTION_DAYS,
                    };
                }
                first_kind = Some(kind);
                first_level = optional_event_string(&event.fields, "level")?;
            }
            self.validate_event_node_link(&event.fields)?;
            visit(&event, text)
                .map_err(|message| JournalReadError::new("journal.replay_projection", message))?;
            last_event = Some(event.fields);
        }
        drop(reader);
        let (last_kind, last_outcome, last_time, last_run_id, last_events) =
            if let Some(event) = last_event.as_ref() {
                (
                    Some(event_string(event, "kind")?),
                    optional_event_string(event, "outcome")?,
                    optional_event_string(event, "time")?,
                    optional_event_string(event, "run_id")?,
                    optional_event_u64(event, "events")?,
                )
            } else {
                (None, None, None, None, None)
            };
        let summary = JournalSummary {
            events: seq,
            retention_days,
            bytes,
            sha256: hex_sha256(digest.clone().finalize().as_slice()),
            final_hash: chain,
            first_kind,
            first_level,
            last_kind,
            last_outcome,
            last_time,
            last_run_id,
            last_events,
        };
        let final_stamp = FileStamp::from_metadata(&journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot re-inspect open run journal: {error}"),
            )
        })?);
        let final_named_stamp = journal_path_stamp(&self.run_dir)?;
        if !current_stamp.same_identity(final_stamp)
            || !final_stamp.same_identity(final_named_stamp)
            || final_stamp.len != current_stamp.len
            || (completion.is_some() && final_stamp.modified != current_stamp.modified)
        {
            return Err(JournalReadError::new(
                "journal.file_changed",
                "run journal changed while sealed evidence was being read",
            ));
        }
        if let Some(seal) = completion {
            if summary.bytes != seal.journal_bytes
                || summary.sha256 != seal.journal_sha256
                || summary.events != seal.journal_events
                || hex_sha256(&summary.final_hash) != seal.journal_final_hash
            {
                return Err(JournalReadError::new(
                    "journal.completed_file_changed",
                    "sealed journal content no longer matches its completion seal",
                ));
            }
            journal.checkpoints = sealed_checkpoints;
            journal.stamp = final_stamp;
            journal.sealed_cache = Some(SealedJournalCache {
                stamp: final_stamp,
                events: summary.events,
                bytes: summary.bytes,
            });
        }
        Ok(summary)
    }

    fn events_page(&self, after: u64, limit: usize) -> Result<Vec<u8>, JournalReadError> {
        self.events_page_with_scan_limit(after, limit, MAX_SCAN_BYTES)
    }

    /// Project exact-schema observations from one already bounded and
    /// chain-validated raw-event page. `next_after` remains the raw journal
    /// cursor, so pages containing no observations still make progress.
    fn observations_page(&self, after: u64, limit: usize) -> Result<Vec<u8>, JournalReadError> {
        let page = self.events_page(after, limit)?;
        let text = std::str::from_utf8(&page).map_err(|_| {
            JournalReadError::new(
                "observation.invalid_page",
                "validated event page is not UTF-8",
            )
        })?;
        let value = json::parse(text).map_err(|error| {
            JournalReadError::new(
                "observation.invalid_page",
                format!("cannot parse validated event page: {error}"),
            )
        })?;
        let Some(Value::List(events)) = field(&value, "events").map_err(observation_page_error)?
        else {
            return Err(JournalReadError::new(
                "observation.invalid_page",
                "validated event page has no event array",
            ));
        };
        let mut observations = Vec::new();
        let mut last_observation_cursor = 0;
        for event in events.borrow().iter() {
            let (_, event_observations) = observation_event_values(event)?;
            for observation in event_observations {
                validate_observation(&observation).map_err(|message| {
                    JournalReadError::new("observation.invalid_record", message)
                })?;
                let cursor = observation_cursor(&observation)?;
                let record_run = observation_run_id(&observation)?;
                if record_run != self.run_id {
                    return Err(JournalReadError::new(
                        "observation.invalid_record",
                        "observation run identity differs from its chained event",
                    ));
                }
                if cursor <= last_observation_cursor {
                    return Err(JournalReadError::new(
                        "observation.invalid_record",
                        "observation cursors are duplicated or out of order",
                    ));
                }
                last_observation_cursor = cursor;
                observations.push(json::try_to_json(&observation).map_err(|error| {
                    JournalReadError::new("observation.invalid_record", error.to_string())
                })?);
            }
        }
        let integrity = field(&value, "integrity")
            .map_err(observation_page_error)?
            .ok_or_else(|| {
                JournalReadError::new("observation.invalid_page", "missing integrity")
            })?;
        let next_after = page_u64(&value, "next_after")?;
        let has_more = page_bool(&value, "has_more")?;
        let scan_truncated = page_bool(&value, "scan_truncated")?;
        let page_truncated = page_bool(&value, "page_truncated")?;
        let integrity = json::try_to_json(&integrity).map_err(|error| {
            JournalReadError::new("observation.invalid_page", error.to_string())
        })?;
        let parent_linkage = match &self.parent_linkage {
            Some(linkage) => format!(
                "{{\"run_id\":\"{}\",\"circuit_id\":\"{}\",\"node_id\":\"{}\"}}",
                json::escape(&linkage.run_id),
                json::escape(&linkage.circuit_id),
                json::escape(&linkage.node_id),
            ),
            None => "null".to_string(),
        };
        Ok(format!(
            "{{\"schema\":\"{OBSERVATION_PAGE_SCHEMA}\",\"integrity\":{integrity},\"parent_linkage\":{parent_linkage},\"observations\":[{}],\"next_after\":{next_after},\"has_more\":{has_more},\"scan_truncated\":{scan_truncated},\"page_truncated\":{page_truncated}}}",
            observations.join(","),
        )
        .into_bytes())
    }

    fn observation_graph(&self) -> Result<Vec<u8>, JournalReadError> {
        build_observation_graph(self)
    }

    fn events_page_with_scan_limit(
        &self,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
    ) -> Result<Vec<u8>, JournalReadError> {
        self.events_page_inner(after, limit, max_scan_bytes, None)
    }

    #[cfg(test)]
    fn events_page_with_interleave_hook(
        &self,
        after: u64,
        limit: usize,
        hook: impl FnOnce() + 'static,
    ) -> Result<Vec<u8>, JournalReadError> {
        self.events_page_inner(after, limit, MAX_SCAN_BYTES, Some(Box::new(hook)))
    }

    fn events_page_inner(
        &self,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
        mut interleave_hook: Option<Box<dyn FnOnce()>>,
    ) -> Result<Vec<u8>, JournalReadError> {
        let completion = self
            .refresh_completion()
            .map_err(|message| JournalReadError::new("journal.completion_changed", message))?;
        let mut journal = self.journal.lock().map_err(|_| {
            JournalReadError::new("journal.unavailable", "debug journal lock is poisoned")
        })?;
        if let Some(seal) = &completion {
            return self.sealed_events_page_locked(
                &mut journal,
                seal,
                after,
                limit,
                max_scan_bytes,
                interleave_hook,
            );
        }
        if let Some(hook) = interleave_hook.take() {
            hook();
        }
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
        if !current_stamp.same_identity(journal_path_stamp(&self.run_dir)?) {
            return Err(JournalReadError::new(
                "journal.file_replaced",
                "the named journal no longer identifies the validated open file",
            ));
        }
        if let Some(completion) = &completion {
            if file_len != completion.journal_bytes {
                return Err(JournalReadError::new(
                    "journal.completed_file_changed",
                    format!(
                        "sealed journal length changed from {} to {file_len} bytes",
                        completion.journal_bytes
                    ),
                ));
            }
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
        let page_read_limit = file_len.saturating_sub(start_offset);
        let mut reader = BufReader::new((&mut journal.file).take(page_read_limit));
        let mut events = Vec::new();
        let mut events_bytes = 512;
        let mut next_after = after;
        let mut scanned = 0;
        let mut prior_seq = start.seq;
        let mut observation_cursor = start.observation_cursor;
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
            self.validate_event_node_link(&validated.fields)?;
            observation_cursor = self.validate_observation_event(&validated, observation_cursor)?;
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
                    observation_cursor,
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

    fn sealed_events_page_locked(
        &self,
        journal: &mut JournalState,
        seal: &RunCompletion,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
        interleave_hook: Option<Box<dyn FnOnce()>>,
    ) -> Result<Vec<u8>, JournalReadError> {
        #[cfg(unix)]
        if journal
            .sealed_cache
            .is_some_and(|cache| cache.stamp.modified.is_some())
        {
            return self.sealed_events_page_cached_locked(
                journal,
                seal,
                after,
                limit,
                max_scan_bytes,
                interleave_hook,
            );
        }
        self.sealed_events_page_full_scan_locked(
            journal,
            seal,
            after,
            limit,
            max_scan_bytes,
            interleave_hook,
        )
    }

    #[cfg(unix)]
    fn sealed_events_page_cached_locked(
        &self,
        journal: &mut JournalState,
        seal: &RunCompletion,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
        mut interleave_hook: Option<Box<dyn FnOnce()>>,
    ) -> Result<Vec<u8>, JournalReadError> {
        let cache = journal.sealed_cache.ok_or_else(|| {
            JournalReadError::new("journal.unavailable", "sealed journal cache disappeared")
        })?;
        if cache.bytes != seal.journal_bytes || cache.events != seal.journal_events {
            return Err(JournalReadError::new(
                "journal.completed_file_changed",
                "sealed journal cache no longer matches its completion pins",
            ));
        }
        let initial_stamp =
            FileStamp::from_metadata(&journal.file.metadata().map_err(|error| {
                JournalReadError::new(
                    "journal.io_error",
                    format!("cannot inspect cached run journal: {error}"),
                )
            })?);
        let initial_named_stamp = journal_path_stamp(&self.run_dir)?;
        if !cache.stamp.same_immutable_content(initial_stamp)
            || !initial_stamp.same_immutable_content(initial_named_stamp)
        {
            return Err(JournalReadError::new(
                "journal.completed_file_changed",
                "sealed journal identity or content stamp changed",
            ));
        }
        let start = journal
            .checkpoints
            .iter()
            .rev()
            .find(|checkpoint| checkpoint.seq <= after && checkpoint.offset <= cache.bytes)
            .cloned()
            .unwrap_or_default();
        journal
            .file
            .seek(SeekFrom::Start(start.offset))
            .map_err(|error| {
                JournalReadError::new(
                    "journal.io_error",
                    format!("cannot seek cached run journal: {error}"),
                )
            })?;
        if let Some(hook) = interleave_hook.take() {
            hook();
        }
        let mut reader = BufReader::new(&mut journal.file);
        let mut events = Vec::new();
        let mut events_bytes = 512;
        let mut next_after = after;
        let mut seq = start.seq;
        let mut observation_cursor = start.observation_cursor;
        let mut chain_hash = start.chain_hash;
        let mut scanned = 0_usize;
        let mut scan_truncated = false;
        let mut page_truncated = false;
        let mut line_bytes = Vec::with_capacity(512);
        let mut chain_scratch = Vec::with_capacity(512);
        while seq < cache.events && events.len() < limit && !page_truncated {
            let Some(line) = read_bounded_line_into(&mut reader, &mut line_bytes)? else {
                return Err(JournalReadError::new(
                    "journal.completed_file_changed",
                    "sealed journal ended before its cached event count",
                ));
            };
            scanned = scanned.checked_add(line.consumed).ok_or_else(|| {
                JournalReadError::new("journal.size_overflow", "cached page scan overflowed")
            })?;
            if scanned > max_scan_bytes {
                scan_truncated = true;
                break;
            }
            if !line.complete {
                return Err(JournalReadError::new(
                    "journal.truncated_record",
                    "sealed journal record is not newline-terminated",
                ));
            }
            let expected_seq = seq.checked_add(1).ok_or_else(|| {
                JournalReadError::new("journal.sequence_overflow", "journal sequence overflowed")
            })?;
            let text = std::str::from_utf8(&line_bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            let validated =
                validate_event_reuse(text, expected_seq, chain_hash, &mut chain_scratch)?;
            self.validate_event_node_link(&validated.fields)?;
            observation_cursor = self.validate_observation_event(&validated, observation_cursor)?;
            seq = validated.seq;
            chain_hash = validated.chain_hash;
            if seq <= after {
                continue;
            }
            if events_bytes + line_bytes.len() + 1 > MAX_PAGE_BYTES {
                page_truncated = true;
                break;
            }
            events_bytes += text.len() + 1;
            events.push(text.to_string());
            next_after = seq;
        }
        drop(reader);
        let final_stamp = FileStamp::from_metadata(&journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot re-inspect cached run journal: {error}"),
            )
        })?);
        let final_named_stamp = journal_path_stamp(&self.run_dir)?;
        if !cache.stamp.same_immutable_content(final_stamp)
            || !final_stamp.same_immutable_content(final_named_stamp)
            || !initial_stamp.same_immutable_content(final_stamp)
        {
            return Err(JournalReadError::new(
                "journal.file_changed",
                "sealed journal changed while a cached page was being read",
            ));
        }
        self.verify_completion_artifact(seal)
            .map_err(|message| JournalReadError::new("journal.completion_changed", message))?;
        #[cfg(test)]
        {
            journal.cached_pages += 1;
        }
        let body = format!(
            "{{\"schema\":\"{API_SCHEMA}\",\"integrity\":{{\"manifest\":\"{JOURNAL_INTEGRITY_SCHEMA}\",\"sequence\":\"contiguous\",\"chain\":\"sha256_verified\"}},\"events\":[{}],\"next_after\":{next_after},\"has_more\":{},\"scan_truncated\":{scan_truncated},\"page_truncated\":{page_truncated}}}",
            events.join(","),
            cache.events > next_after,
        );
        Ok(body.into_bytes())
    }

    fn sealed_events_page_full_scan_locked(
        &self,
        journal: &mut JournalState,
        seal: &RunCompletion,
        after: u64,
        limit: usize,
        max_scan_bytes: usize,
        mut interleave_hook: Option<Box<dyn FnOnce()>>,
    ) -> Result<Vec<u8>, JournalReadError> {
        let max_scan_bytes = u64::try_from(max_scan_bytes).unwrap_or(u64::MAX);
        if seal.journal_bytes > max_scan_bytes {
            return Err(JournalReadError::new(
                "journal.scan_limit_exceeded",
                format!(
                    "portable sealed-journal verification requires {} bytes, exceeding the {max_scan_bytes}-byte request scan limit",
                    seal.journal_bytes
                ),
            ));
        }
        #[cfg(test)]
        {
            journal.full_digest_scans += 1;
        }
        let metadata = journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot inspect open run journal: {error}"),
            )
        })?;
        let initial_stamp = FileStamp::from_metadata(&metadata);
        if !journal.stamp.same_identity(initial_stamp)
            || !initial_stamp.same_identity(journal_path_stamp(&self.run_dir)?)
        {
            return Err(JournalReadError::new(
                "journal.file_replaced",
                "the sealed journal file identity changed",
            ));
        }
        if initial_stamp.len != seal.journal_bytes {
            return Err(JournalReadError::new(
                "journal.completed_file_changed",
                format!(
                    "sealed journal length changed from {} to {} bytes",
                    seal.journal_bytes, initial_stamp.len
                ),
            ));
        }
        journal.file.seek(SeekFrom::Start(0)).map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot seek run journal: {error}"),
            )
        })?;
        let read_limit = seal.journal_bytes.checked_add(1).ok_or_else(|| {
            JournalReadError::new("journal.size_overflow", "journal read limit overflowed")
        })?;
        let mut reader = BufReader::new((&mut journal.file).take(read_limit));
        let mut events = Vec::new();
        let mut events_bytes = 512;
        let mut next_after = after;
        let mut page_truncated = false;
        let mut line_bytes = Vec::with_capacity(512);
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        let mut bytes = 0_u64;
        let mut event_count = 0_u64;
        let mut observation_cursor = 0_u64;
        let mut chain_hash = journal_chain_seed();
        let mut chain_scratch = Vec::with_capacity(512);
        while let Some(line) = read_bounded_line_into(&mut reader, &mut line_bytes)? {
            if !line.complete {
                return Err(JournalReadError::new(
                    "journal.truncated_record",
                    "sealed journal record is not newline-terminated",
                ));
            }
            bytes = bytes.checked_add(line.consumed as u64).ok_or_else(|| {
                JournalReadError::new("journal.size_overflow", "journal byte count overflowed")
            })?;
            event_count = event_count.checked_add(1).ok_or_else(|| {
                JournalReadError::new("journal.sequence_overflow", "journal sequence overflowed")
            })?;
            let text = std::str::from_utf8(&line_bytes).map_err(|_| {
                JournalReadError::new("journal.invalid_utf8", "journal event is not valid UTF-8")
            })?;
            let validated =
                validate_event_reuse(text, event_count, chain_hash, &mut chain_scratch)?;
            self.validate_event_node_link(&validated.fields)?;
            observation_cursor = self.validate_observation_event(&validated, observation_cursor)?;
            chain_hash = validated.chain_hash;
            digest.update(&line_bytes);
            digest.update(b"\n");
            if event_count > after && events.len() < limit && !page_truncated {
                if events_bytes + line_bytes.len() + 1 > MAX_PAGE_BYTES {
                    page_truncated = true;
                } else {
                    events_bytes += text.len() + 1;
                    events.push(text.to_string());
                    next_after = event_count;
                }
            }
            if let Some(hook) = interleave_hook.take() {
                hook();
            }
        }
        drop(reader);
        let final_stamp = FileStamp::from_metadata(&journal.file.metadata().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot re-inspect open run journal: {error}"),
            )
        })?);
        let final_named_stamp = journal_path_stamp(&self.run_dir)?;
        if !initial_stamp.same_identity(final_stamp)
            || !final_stamp.same_identity(final_named_stamp)
            || final_stamp.len != initial_stamp.len
            || final_stamp.modified != initial_stamp.modified
        {
            return Err(JournalReadError::new(
                "journal.file_changed",
                "run journal changed while sealed evidence was being read",
            ));
        }
        // Loading the completion performed the full JSON, sequence, node-link,
        // and chain validation. Exact digest equality proves this is the same
        // bounded byte stream, so a page read need not reparse every record.
        if bytes != seal.journal_bytes
            || event_count != seal.journal_events
            || hex_sha256(digest.finish().as_ref()) != seal.journal_sha256
        {
            return Err(JournalReadError::new(
                "journal.completed_file_changed",
                "sealed journal content no longer matches its completion seal",
            ));
        }
        self.verify_completion_artifact(seal)
            .map_err(|message| JournalReadError::new("journal.completion_changed", message))?;
        let body = format!(
            "{{\"schema\":\"{API_SCHEMA}\",\"integrity\":{{\"manifest\":\"{JOURNAL_INTEGRITY_SCHEMA}\",\"sequence\":\"contiguous\",\"chain\":\"sha256_verified\"}},\"events\":[{}],\"next_after\":{next_after},\"has_more\":{},\"scan_truncated\":false,\"page_truncated\":{page_truncated}}}",
            events.join(","),
            event_count > next_after,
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

    fn validate_event_node_link(
        &self,
        event: &BTreeMap<String, Value>,
    ) -> Result<(), JournalReadError> {
        let source_id = event.get("source_id");
        let node_id = event.get("node_id");
        if source_id.is_none() && node_id.is_none() {
            return Ok(());
        }
        let (Some(Value::Str(source_id)), Some(Value::Str(node_id))) = (source_id, node_id) else {
            return Err(JournalReadError::new(
                "journal.invalid_node_link",
                "journal event source_id and node_id must be paired strings",
            ));
        };
        if !valid_source_id(source_id) || !valid_ast_node_id(node_id) {
            return Err(JournalReadError::new(
                "journal.invalid_node_link",
                "journal event source/AST node link is not canonical",
            ));
        }
        let Some(sources) = &self.sources else {
            return Err(JournalReadError::new(
                "journal.invalid_node_link",
                "journal event links an AST node without a pinned source snapshot",
            ));
        };
        if sources
            .node_sources
            .get(node_id.as_str())
            .map(String::as_str)
            != Some(source_id.as_str())
        {
            return Err(JournalReadError::new(
                "journal.invalid_node_link",
                "journal event links an AST node outside its pinned source",
            ));
        }
        Ok(())
    }

    fn validate_observation_event(
        &self,
        event: &ValidatedEvent,
        previous_cursor: u64,
    ) -> Result<u64, JournalReadError> {
        let (_, observations) = validated_event_observations(event)?;
        if !observations.is_empty() {
            self.validate_observation_event_linkage(&event.fields)?;
        }
        let mut cursor = previous_cursor;
        for observation in observations {
            validate_observation(&observation)
                .map_err(|message| JournalReadError::new("observation.invalid_record", message))?;
            let next = observation_cursor(&observation)?;
            let expected = cursor.checked_add(1).ok_or_else(|| {
                JournalReadError::new(
                    "observation.cursor_overflow",
                    "typed observation cursor overflowed",
                )
            })?;
            if next != expected || observation_run_id(&observation)? != self.run_id {
                return Err(JournalReadError::new(
                    "observation.invalid_record",
                    format!(
                        "observation cursor {next} must equal {expected} and match its chained event/run identity"
                    ),
                ));
            }
            cursor = next;
        }
        Ok(cursor)
    }

    /// Fail closed on any disagreement between an observation event's parent
    /// stamp and the run manifest: a spliced journal from a different parent
    /// context, a forged stamp on a root run, or a partially stripped stamp
    /// all poison the page instead of silently joining wrong streams.
    fn validate_observation_event_linkage(
        &self,
        fields: &std::collections::BTreeMap<String, Value>,
    ) -> Result<(), JournalReadError> {
        let stamp = |name: &str| match fields.get(name) {
            Some(Value::Str(text)) => Some(text.as_str()),
            _ => None,
        };
        match &self.parent_linkage {
            Some(linkage) => {
                if stamp("parent_run_id") != Some(linkage.run_id.as_str())
                    || stamp("parent_circuit_id") != Some(linkage.circuit_id.as_str())
                    || stamp("parent_node_id") != Some(linkage.node_id.as_str())
                {
                    return Err(JournalReadError::new(
                        "observation.linkage_mismatch",
                        "observation event parent linkage differs from the run manifest",
                    ));
                }
            }
            None => {
                if fields.contains_key("parent_run_id")
                    || fields.contains_key("parent_circuit_id")
                    || fields.contains_key("parent_node_id")
                {
                    return Err(JournalReadError::new(
                        "observation.linkage_mismatch",
                        "observation event claims a parent linkage the run manifest does not declare",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn observation_graph_error(message: impl Into<String>) -> JournalReadError {
    JournalReadError::new("observation.graph_invalid", message)
}

fn valid_run_store_id(value: &str) -> bool {
    value.starts_with("run-")
        && value.len() <= 512
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn preview_linked_run(run_dir: &Path) -> Result<Option<LinkedRunPreview>, String> {
    let mut manifest_file =
        open_fixed_file(run_dir, "manifest.json", MAX_MANIFEST_BYTES, "run manifest")?;
    let manifest = read_fixed_file(&mut manifest_file, MAX_MANIFEST_BYTES, "run manifest")?;
    let text = std::str::from_utf8(&manifest)
        .map_err(|_| "linked run manifest is not valid UTF-8".to_string())?;
    validate_json_depth(text)?;
    let parsed =
        json::parse(text).map_err(|error| format!("invalid linked run manifest: {error}"))?;
    require_string(&parsed, "schema", MANIFEST_SCHEMA)?;
    require_string(&parsed, "event_schema", EVENT_SCHEMA)?;
    require_string(&parsed, "journal_path", "journal.jsonl")?;
    validate_manifest_integrity(&parsed)?;
    let run_id = bounded_string(&parsed, "run_id", 512)?;
    if !valid_run_store_id(&run_id)
        || run_dir.file_name().and_then(|name| name.to_str()) != Some(run_id.as_str())
    {
        return Err("linked run manifest id does not match a canonical run directory".into());
    }
    Ok(
        parse_parent_linkage(&parsed)?.map(|linkage| LinkedRunPreview {
            run_id,
            path: run_dir.to_path_buf(),
            linkage,
        }),
    )
}

fn linked_run_previews(
    runs_root: &Path,
    selected_run_id: &str,
) -> Result<Vec<LinkedRunPreview>, JournalReadError> {
    let canonical_root = fs::canonicalize(runs_root).map_err(|error| {
        observation_graph_error(format!("cannot resolve the linked run store: {error}"))
    })?;
    let entries = fs::read_dir(&canonical_root).map_err(|error| {
        observation_graph_error(format!("cannot enumerate the linked run store: {error}"))
    })?;
    let mut scanned = 0_usize;
    let mut previews = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            observation_graph_error(format!("cannot enumerate a linked run entry: {error}"))
        })?;
        let Some(run_id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if run_id == selected_run_id || !valid_run_store_id(&run_id) {
            continue;
        }
        scanned = scanned
            .checked_add(1)
            .ok_or_else(|| observation_graph_error("linked run scan counter exhausted"))?;
        if scanned > MAX_LINKED_RUN_SCAN {
            return Err(observation_graph_error(format!(
                "linked run scan exceeds the {MAX_LINKED_RUN_SCAN}-directory limit"
            )));
        }
        let metadata = entry.metadata().map_err(|error| {
            observation_graph_error(format!("cannot inspect linked run {run_id}: {error}"))
        })?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(observation_graph_error(format!(
                "linked run {run_id} is not a real directory"
            )));
        }
        let path = fs::canonicalize(entry.path()).map_err(|error| {
            observation_graph_error(format!("cannot resolve linked run {run_id}: {error}"))
        })?;
        if path.parent() != Some(canonical_root.as_path()) {
            return Err(observation_graph_error(format!(
                "linked run {run_id} escapes its run store"
            )));
        }
        if let Some(preview) = preview_linked_run(&path).map_err(observation_graph_error)? {
            previews.push(preview);
        }
    }
    previews.sort_unstable_by(|left, right| left.run_id.as_bytes().cmp(right.run_id.as_bytes()));
    Ok(previews)
}

fn collect_run_observations(
    run: &DebugRun,
    remaining_observations: &mut usize,
    remaining_pages: &mut usize,
) -> Result<CollectedObservationRun, JournalReadError> {
    let mut after = 0_u64;
    let mut last_cursor = 0_u64;
    let mut integrity = None;
    let mut integrity_json = None;
    let mut observations = Vec::new();
    loop {
        if *remaining_pages == 0 {
            return Err(observation_graph_error(format!(
                "merged observation pagination exceeds the {MAX_MERGED_OBSERVATION_PAGES}-page limit"
            )));
        }
        *remaining_pages -= 1;
        let page = run.observations_page(after, MAX_PAGE_EVENTS)?;
        let text = std::str::from_utf8(&page)
            .map_err(|_| observation_graph_error("merged observation page is not UTF-8"))?;
        let value = json::parse(text).map_err(|error| {
            observation_graph_error(format!("cannot parse merged observation page: {error}"))
        })?;
        let page_integrity = field(&value, "integrity")
            .map_err(observation_graph_error)?
            .ok_or_else(|| observation_graph_error("merged observation page lacks integrity"))?;
        let encoded_integrity = json::try_to_json(&page_integrity)
            .map_err(|error| observation_graph_error(error.to_string()))?;
        if integrity_json
            .as_ref()
            .is_some_and(|known| known != &encoded_integrity)
        {
            return Err(observation_graph_error(
                "merged observation integrity drifted between pages",
            ));
        }
        integrity_json.get_or_insert(encoded_integrity);
        integrity.get_or_insert(page_integrity);
        let Some(Value::List(page_observations)) =
            field(&value, "observations").map_err(observation_graph_error)?
        else {
            return Err(observation_graph_error(
                "merged observation page lacks its record array",
            ));
        };
        let page_observations = page_observations.borrow();
        if page_observations.len() > *remaining_observations {
            return Err(observation_graph_error(format!(
                "merged observation graph exceeds the {MAX_MERGED_OBSERVATIONS}-record limit"
            )));
        }
        for observation in page_observations.iter() {
            let cursor = observation_cursor(observation)?;
            let expected = last_cursor
                .checked_add(1)
                .ok_or_else(|| observation_graph_error("merged observation cursor exhausted"))?;
            if cursor != expected {
                return Err(observation_graph_error(format!(
                    "run {} observation cursor {cursor} must equal {expected}",
                    run.run_id
                )));
            }
            last_cursor = cursor;
            observations.push(observation.clone());
        }
        *remaining_observations -= page_observations.len();
        let next_after = page_u64(&value, "next_after")?;
        let has_more = page_bool(&value, "has_more")?;
        if has_more && next_after <= after {
            return Err(observation_graph_error(
                "merged observation pagination made no progress",
            ));
        }
        after = next_after;
        if !has_more {
            break;
        }
    }
    Ok(CollectedObservationRun {
        run_id: run.run_id.clone(),
        linkage: run.parent_linkage.clone(),
        integrity: integrity
            .ok_or_else(|| observation_graph_error("merged run has no integrity page"))?,
        observations,
    })
}

fn build_observation_graph(selected: &DebugRun) -> Result<Vec<u8>, JournalReadError> {
    let runs_root = selected
        .run_dir
        .parent()
        .ok_or_else(|| observation_graph_error("selected run has no bounded run store"))?;
    let previews = linked_run_previews(runs_root, &selected.run_id)?;
    let mut seen_ancestors = BTreeSet::from([selected.run_id.clone()]);
    let mut ancestors = Vec::new();
    let mut linkage = selected.parent_linkage.clone();
    while let Some(parent_linkage) = linkage {
        if ancestors.len() >= MAX_LINKED_RUN_DEPTH {
            return Err(observation_graph_error(format!(
                "linked run ancestry exceeds the {MAX_LINKED_RUN_DEPTH}-level limit"
            )));
        }
        if !valid_run_store_id(&parent_linkage.run_id)
            || !seen_ancestors.insert(parent_linkage.run_id.clone())
        {
            return Err(observation_graph_error(
                "linked run ancestry is cyclic or has an invalid run id",
            ));
        }
        let parent = DebugRun::open(&runs_root.join(&parent_linkage.run_id))
            .map_err(observation_graph_error)?;
        linkage = parent.parent_linkage.clone();
        ancestors.push(parent);
    }
    ancestors.reverse();
    if ancestors.len() + 1 > MAX_LINKED_RUNS {
        return Err(observation_graph_error(format!(
            "linked observation graph exceeds the {MAX_LINKED_RUNS}-run limit"
        )));
    }

    let mut remaining_observations = MAX_MERGED_OBSERVATIONS;
    let mut remaining_pages = MAX_MERGED_OBSERVATION_PAGES;
    let mut runs = Vec::new();
    let mut accepted = BTreeSet::new();
    for ancestor in &ancestors {
        runs.push(collect_run_observations(
            ancestor,
            &mut remaining_observations,
            &mut remaining_pages,
        )?);
        accepted.insert(ancestor.run_id.clone());
    }
    runs.push(collect_run_observations(
        selected,
        &mut remaining_observations,
        &mut remaining_pages,
    )?);
    accepted.insert(selected.run_id.clone());

    let mut frontier = accepted.clone();
    for depth in 0..=MAX_LINKED_RUN_DEPTH {
        let candidates = previews
            .iter()
            .filter(|preview| {
                !accepted.contains(&preview.run_id) && frontier.contains(&preview.linkage.run_id)
            })
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            break;
        }
        if depth == MAX_LINKED_RUN_DEPTH {
            return Err(observation_graph_error(format!(
                "linked run descendants exceed the {MAX_LINKED_RUN_DEPTH}-level limit"
            )));
        }
        if runs.len() + candidates.len() > MAX_LINKED_RUNS {
            return Err(observation_graph_error(format!(
                "linked observation graph exceeds the {MAX_LINKED_RUNS}-run limit"
            )));
        }
        let mut next_frontier = BTreeSet::new();
        for preview in candidates {
            let child = DebugRun::open(&preview.path).map_err(observation_graph_error)?;
            let Some(child_linkage) = &child.parent_linkage else {
                return Err(observation_graph_error(format!(
                    "linked child {} lost its parent observation identity",
                    child.run_id
                )));
            };
            if child_linkage.run_id != preview.linkage.run_id
                || child_linkage.circuit_id != preview.linkage.circuit_id
                || child_linkage.node_id != preview.linkage.node_id
            {
                return Err(observation_graph_error(format!(
                    "linked child {} changed identity after discovery",
                    child.run_id
                )));
            }
            runs.push(collect_run_observations(
                &child,
                &mut remaining_observations,
                &mut remaining_pages,
            )?);
            accepted.insert(child.run_id.clone());
            next_frontier.insert(child.run_id);
        }
        frontier = next_frontier;
    }

    validate_merged_observation_topology(&runs)?;
    encode_observation_graph(selected, &runs)
}

fn required_graph_field(value: &Value, name: &str) -> Result<Value, JournalReadError> {
    field(value, name)
        .map_err(observation_graph_error)?
        .ok_or_else(|| observation_graph_error(format!("observation lacks field {name:?}")))
}

fn graph_string(value: &Value, name: &str) -> Result<String, JournalReadError> {
    bounded_string(value, name, 512).map_err(observation_graph_error)
}

fn validate_merged_observation_topology(
    runs: &[CollectedObservationRun],
) -> Result<(), JournalReadError> {
    let mut nodes = BTreeMap::new();
    let mut node_circuits = BTreeMap::new();
    for run in runs {
        for observation in &run.observations {
            let record = required_graph_field(observation, "record")?;
            if graph_string(&record, "type")? != "node" {
                continue;
            }
            let node_id = graph_string(&record, "node_id")?;
            if nodes.insert(node_id.clone(), run.run_id.clone()).is_some() {
                return Err(observation_graph_error(format!(
                    "merged graph contains duplicate node {node_id}"
                )));
            }
            node_circuits.insert(node_id, graph_string(observation, "circuit_id")?);
        }
    }
    for run in runs {
        if let Some(linkage) = &run.linkage {
            if nodes.get(&linkage.node_id) != Some(&linkage.run_id)
                || node_circuits.get(&linkage.node_id) != Some(&linkage.circuit_id)
            {
                return Err(observation_graph_error(format!(
                    "run {} parent linkage does not resolve to its declared graph node",
                    run.run_id
                )));
            }
        }
    }

    let mut adjacency = nodes
        .keys()
        .map(|node| (node.clone(), BTreeSet::new()))
        .collect::<BTreeMap<_, _>>();
    let mut indegree = nodes
        .keys()
        .map(|node| (node.clone(), 0_usize))
        .collect::<BTreeMap<_, _>>();
    let mut add_arc = |from: String, to: String| -> Result<(), JournalReadError> {
        if from == to {
            return Err(observation_graph_error(format!(
                "merged graph contains self-cycle {from}"
            )));
        }
        if !nodes.contains_key(&from) || !nodes.contains_key(&to) {
            return Err(observation_graph_error(format!(
                "merged graph edge {from} -> {to} is dangling"
            )));
        }
        let targets = adjacency
            .get_mut(&from)
            .expect("declared graph node has adjacency");
        if targets.insert(to.clone()) {
            *indegree
                .get_mut(&to)
                .expect("declared graph node has indegree") += 1;
        }
        Ok(())
    };

    for run in runs {
        let mut linked_node = false;
        let mut linked_edge = false;
        for observation in &run.observations {
            let record = required_graph_field(observation, "record")?;
            let kind = graph_string(&record, "type")?;
            match kind.as_str() {
                "node" => {
                    let node_id = graph_string(&record, "node_id")?;
                    match required_graph_field(&record, "parent_id")? {
                        Value::None => {}
                        Value::Str(parent_id) => {
                            if run
                                .linkage
                                .as_ref()
                                .is_some_and(|linkage| linkage.node_id == parent_id.as_str())
                            {
                                linked_node = true;
                            }
                            add_arc((*parent_id).clone(), node_id)?;
                        }
                        _ => {
                            return Err(observation_graph_error(
                                "observation node parent id is not nullable text",
                            ))
                        }
                    }
                }
                "edge" => {
                    let from = graph_string(&record, "from")?;
                    let to = graph_string(&record, "to")?;
                    if run
                        .linkage
                        .as_ref()
                        .is_some_and(|linkage| linkage.node_id == from)
                    {
                        linked_edge = true;
                    }
                    add_arc(from, to)?;
                }
                "gap" => {}
                _ => {
                    let node_id = graph_string(&record, "node_id")?;
                    if !nodes.contains_key(&node_id) {
                        return Err(observation_graph_error(format!(
                            "merged graph record references undeclared node {node_id}"
                        )));
                    }
                }
            }
        }
        if run.linkage.is_some()
            && run.observations.iter().any(|observation| {
                required_graph_field(observation, "record")
                    .and_then(|record| graph_string(&record, "type"))
                    .is_ok_and(|kind| kind == "node")
            })
            && (!linked_node || !linked_edge)
        {
            return Err(observation_graph_error(format!(
                "run {} does not graft its first process node to the declared parent",
                run.run_id
            )));
        }
    }
    drop(add_arc);

    let mut ready = indegree
        .iter()
        .filter_map(|(node, degree)| (*degree == 0).then_some(node.clone()))
        .collect::<Vec<_>>();
    let mut visited = 0_usize;
    let mut index = 0_usize;
    while let Some(node) = ready.get(index).cloned() {
        index += 1;
        visited += 1;
        for target in adjacency
            .get(&node)
            .expect("declared graph node has adjacency")
        {
            let degree = indegree
                .get_mut(target)
                .expect("declared graph node has indegree");
            *degree -= 1;
            if *degree == 0 {
                ready.push(target.clone());
            }
        }
    }
    if visited != nodes.len() {
        return Err(observation_graph_error(
            "merged observation topology contains a cycle",
        ));
    }
    Ok(())
}

fn encode_observation_graph(
    selected: &DebugRun,
    runs: &[CollectedObservationRun],
) -> Result<Vec<u8>, JournalReadError> {
    let root_run_id = runs
        .first()
        .map(|run| run.run_id.as_str())
        .ok_or_else(|| observation_graph_error("merged observation graph has no runs"))?;
    let mut encoded_runs = Vec::with_capacity(runs.len());
    let mut encoded_observations = Vec::new();
    for run in runs {
        let linkage = run.linkage.as_ref().map_or_else(
            || "null".to_string(),
            |linkage| {
                format!(
                    "{{\"run_id\":\"{}\",\"circuit_id\":\"{}\",\"node_id\":\"{}\"}}",
                    json::escape(&linkage.run_id),
                    json::escape(&linkage.circuit_id),
                    json::escape(&linkage.node_id),
                )
            },
        );
        let integrity = json::try_to_json(&run.integrity)
            .map_err(|error| observation_graph_error(error.to_string()))?;
        encoded_runs.push(format!(
            "{{\"run_id\":\"{}\",\"parent_linkage\":{linkage},\"integrity\":{integrity},\"clock\":\"run_local_monotonic_ns\"}}",
            json::escape(&run.run_id),
        ));
        for observation in &run.observations {
            encoded_observations.push(
                json::try_to_json(observation)
                    .map_err(|error| observation_graph_error(error.to_string()))?,
            );
        }
    }
    let body = format!(
        "{{\"schema\":\"{OBSERVATION_GRAPH_SCHEMA}\",\"root_run_id\":\"{}\",\"selected_run_id\":\"{}\",\"runs\":[{}],\"observations\":[{}]}}",
        json::escape(root_run_id),
        json::escape(&selected.run_id),
        encoded_runs.join(","),
        encoded_observations.join(","),
    )
    .into_bytes();
    if body.len() > MAX_PAGE_BYTES {
        return Err(observation_graph_error(format!(
            "merged observation graph exceeds the {MAX_PAGE_BYTES}-byte response limit"
        )));
    }
    Ok(body)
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
        // Unix and Windows expose stable filesystem/file identity pairs, so the
        // index and every source must be physically distinct.
        #[cfg(any(unix, windows))]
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
                "declaration_ast_sha256",
                "ast_node_count",
                "ast_node_sha256",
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
        let expected_declaration_ast = bounded_string(&parsed, "declaration_ast_sha256", 64)?;
        canonical_sha256(&expected_declaration_ast, "declaration AST")?;
        let expected_ast_nodes =
            bounded_integer(&parsed, "ast_node_count", MAX_SNAPSHOT_AST_NODES as u64)?;
        let expected_ast_node_digest = bounded_string(&parsed, "ast_node_sha256", 64)?;
        canonical_sha256(&expected_ast_node_digest, "AST node index")?;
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
        let mut ast_node_count = 0_u64;
        let mut source_set = Vec::with_capacity(source_values.len());
        let mut origins = BTreeMap::new();
        let mut declaration_ast_fields = Vec::with_capacity(source_values.len());
        let mut ast_node_fields = Vec::with_capacity(source_values.len());
        let mut node_sources = BTreeMap::new();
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
                    "ast_nodes",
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
            let nodes = validate_ast_nodes(source, bytes, &mut ast_node_count)?;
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
            #[cfg(any(unix, windows))]
            if !physical_files.insert((file.stamp.device, file.stamp.inode)) {
                return Err(format!(
                    "source snapshot {source_id} aliases another artifact through a hardlink"
                ));
            }
            for declaration in &spans {
                if !text.is_char_boundary(declaration.start)
                    || !text.is_char_boundary(declaration.end)
                {
                    return Err(format!(
                        "source snapshot {source_id} has a declaration span inside a UTF-8 code point"
                    ));
                }
                let expected = stable_declaration_node_id(
                    &source_id,
                    &declaration.kind,
                    &declaration.name,
                    declaration.start as u32,
                    declaration.end as u32,
                    text,
                )?;
                if declaration.node_id != expected {
                    return Err(format!(
                        "source snapshot {source_id} has a declaration node id that does not match its pinned source span"
                    ));
                }
            }
            let mut known_parents = spans
                .iter()
                .map(|declaration| declaration.node_id.clone())
                .collect::<BTreeSet<_>>();
            for (ordinal, node) in nodes.iter().enumerate() {
                if !known_parents.contains(&node.parent_id) {
                    return Err(format!(
                        "source snapshot {source_id} AST node parent is absent or not preorder"
                    ));
                }
                if !text.is_char_boundary(node.start) || !text.is_char_boundary(node.end) {
                    return Err(format!(
                        "source snapshot {source_id} has an AST node span inside a UTF-8 code point"
                    ));
                }
                let expected = stable_ast_node_id(
                    &source_id,
                    &node.parent_id,
                    ordinal,
                    &node.kind,
                    node.start as u32,
                    node.end as u32,
                    text,
                )?;
                if node.node_id != expected || !known_parents.insert(node.node_id.clone()) {
                    return Err(format!(
                        "source snapshot {source_id} has a duplicate or non-recomputable AST node id"
                    ));
                }
                if node_sources
                    .insert(node.node_id.clone(), source_id.clone())
                    .is_some()
                {
                    return Err("source snapshot contains duplicate AST node ids".into());
                }
            }
            source_set.push((module_id.clone(), source_id.clone()));
            declaration_ast_fields.push((
                module_id.clone(),
                source_id.clone(),
                origin_label.clone(),
                spans
                    .iter()
                    .map(|declaration| declaration.node_id.clone())
                    .collect(),
            ));
            ast_node_fields.push((
                module_id.clone(),
                source_id.clone(),
                nodes.iter().map(|node| node.node_id.clone()).collect(),
            ));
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
        if total_bytes != expected_total
            || declaration_count != expected_declarations
            || ast_node_count != expected_ast_nodes
        {
            return Err("source snapshot aggregate counts do not match the index".into());
        }
        if declaration_count + ast_node_count > MAX_SNAPSHOT_INDEX_NODES as u64 {
            return Err("source snapshot exceeds its bounded JSON index node limit".into());
        }
        if declaration_ast_digest_fields(&declaration_ast_fields) != expected_declaration_ast {
            return Err("source snapshot declaration-AST digest does not match its nodes".into());
        }
        if ast_node_digest_fields(&ast_node_fields) != expected_ast_node_digest {
            return Err("source snapshot AST-node digest does not match its nodes".into());
        }
        validate_execution_provenance(
            manifest,
            &source_set,
            &origins,
            &expected_declaration_ast,
            declaration_count,
            &expected_ast_node_digest,
            ast_node_count,
        )?;
        Ok(Some(SourceStore {
            index: Mutex::new(index),
            sources,
            node_sources,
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
) -> Result<Vec<StoredDeclaration>, String> {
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
        require_object_fields(
            declaration,
            &["node_id", "kind", "name", "span"],
            "source declaration",
        )?;
        let node_id = bounded_string(
            declaration,
            "node_id",
            DECLARATION_NODE_ID_PREFIX.len() + 64,
        )?;
        if !valid_declaration_node_id(&node_id) {
            return Err("source declaration has an invalid node id".into());
        }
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
        spans.push(StoredDeclaration {
            node_id,
            kind,
            name,
            start: start as usize,
            end: end as usize,
        });
    }
    Ok(spans)
}

fn validate_ast_nodes(
    source: &Value,
    source_bytes: u64,
    aggregate: &mut u64,
) -> Result<Vec<StoredAstNode>, String> {
    let Some(Value::List(nodes)) = field(source, "ast_nodes")? else {
        return Err("source snapshot ast_nodes must be an array".into());
    };
    let nodes = nodes.borrow();
    if nodes.len() > MAX_AST_NODES_PER_SOURCE {
        return Err("source snapshot exceeds its per-source AST node limit".into());
    }
    *aggregate = aggregate
        .checked_add(nodes.len() as u64)
        .ok_or_else(|| "source snapshot AST node count overflowed".to_string())?;
    if *aggregate > MAX_SNAPSHOT_AST_NODES as u64 {
        return Err("source snapshot exceeds its aggregate AST node limit".into());
    }
    let mut stored = Vec::with_capacity(nodes.len());
    for node in nodes.iter() {
        require_object_fields(
            node,
            &["node_id", "parent_id", "kind", "span"],
            "source AST node",
        )?;
        let node_id = bounded_string(node, "node_id", AST_NODE_ID_PREFIX.len() + 64)?;
        if !valid_ast_node_id(&node_id) {
            return Err("source AST node has an invalid node id".into());
        }
        let parent_id = bounded_string(node, "parent_id", DECLARATION_NODE_ID_PREFIX.len() + 64)?;
        if !valid_declaration_node_id(&parent_id) && !valid_ast_node_id(&parent_id) {
            return Err("source AST node has an invalid parent id".into());
        }
        let kind = bounded_string(node, "kind", 32)?;
        if !matches!(
            kind.as_str(),
            "statement" | "expression" | "equation.item" | "equation.expression"
        ) {
            return Err("source AST node has an unsupported kind".into());
        }
        let span = required_field(node, "span")?;
        require_object_fields(&span, &["start", "end"], "source AST node span")?;
        let start = bounded_integer(&span, "start", source_bytes)?;
        let end = bounded_integer(&span, "end", source_bytes)?;
        if start > end {
            return Err("source AST node span starts after it ends".into());
        }
        stored.push(StoredAstNode {
            node_id,
            parent_id,
            kind,
            start: start as usize,
            end: end as usize,
        });
    }
    Ok(stored)
}

fn validate_execution_provenance(
    manifest: &Value,
    source_set: &[(String, String)],
    origins: &BTreeMap<String, StoredOrigin>,
    declaration_ast_digest: &str,
    declaration_count: u64,
    ast_node_digest: &str,
    ast_node_count: u64,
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
            "declaration_ast",
            "ast_nodes",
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
            "build_source_domain",
            "build_source_sha256",
            "reason",
        ],
        "execution provenance parser",
    )?;
    require_string(&parser, "implementation", "sema-core")?;
    require_string(
        &parser,
        "version_availability",
        "workspace_package_and_source_digest",
    )?;
    require_string(&parser, "version", sema_core::VERSION)?;
    require_string(&parser, "build_source_domain", PARSER_BUILD_DIGEST_DOMAIN)?;
    require_string(&parser, "build_source_sha256", &parser_build_digest())?;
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

    let declaration_ast = required_field(&provenance, "declaration_ast")?;
    require_object_fields(
        &declaration_ast,
        &[
            "availability",
            "algorithm",
            "domain",
            "sha256",
            "node_id_domain",
            "node_count",
            "scope",
            "mutable_after_publication",
            "reason",
        ],
        "execution provenance declaration AST",
    )?;
    require_string(&declaration_ast, "availability", "pinned_top_level")?;
    require_string(&declaration_ast, "algorithm", "sha256")?;
    require_string(&declaration_ast, "domain", DECLARATION_AST_DIGEST_DOMAIN)?;
    require_string(
        &declaration_ast,
        "node_id_domain",
        DECLARATION_NODE_ID_DOMAIN,
    )?;
    require_string(&declaration_ast, "scope", "top_level_declarations")?;
    require_string(&declaration_ast, "reason", DECLARATION_AST_REASON)?;
    let ast_digest = bounded_string(&declaration_ast, "sha256", 64)?;
    canonical_sha256(&ast_digest, "execution provenance declaration AST")?;
    if ast_digest != declaration_ast_digest {
        return Err("execution provenance declaration-AST SHA-256 differs from the index".into());
    }
    if bounded_integer(
        &declaration_ast,
        "node_count",
        MAX_SNAPSHOT_DECLARATIONS as u64,
    )? != declaration_count
    {
        return Err(
            "execution provenance declaration-AST node count differs from the index".into(),
        );
    }

    let ast_nodes = required_field(&provenance, "ast_nodes")?;
    require_object_fields(
        &ast_nodes,
        &[
            "availability",
            "algorithm",
            "domain",
            "sha256",
            "node_id_domain",
            "node_count",
            "scope",
            "mutable_after_publication",
            "reason",
        ],
        "execution provenance AST nodes",
    )?;
    require_string(&ast_nodes, "availability", "pinned_nested")?;
    require_string(&ast_nodes, "algorithm", "sha256")?;
    require_string(&ast_nodes, "domain", AST_NODE_DIGEST_DOMAIN)?;
    require_string(&ast_nodes, "node_id_domain", AST_NODE_ID_DOMAIN)?;
    require_string(&ast_nodes, "scope", "statements_expressions_equations")?;
    require_string(&ast_nodes, "reason", AST_NODE_REASON)?;
    let nested_digest = bounded_string(&ast_nodes, "sha256", 64)?;
    canonical_sha256(&nested_digest, "execution provenance AST nodes")?;
    if nested_digest != ast_node_digest {
        return Err("execution provenance AST-node SHA-256 differs from the index".into());
    }
    if bounded_integer(&ast_nodes, "node_count", MAX_SNAPSHOT_AST_NODES as u64)? != ast_node_count {
        return Err("execution provenance AST-node count differs from the index".into());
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
    if require_bool(&declaration_ast, "mutable_after_publication")? != expected_mutable {
        return Err(
            "execution provenance declaration-AST mutability contradicts patch mode".into(),
        );
    }
    if require_bool(&ast_nodes, "mutable_after_publication")? != expected_mutable {
        return Err("execution provenance AST-node mutability contradicts patch mode".into());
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

fn valid_declaration_node_id(value: &str) -> bool {
    value.len() == DECLARATION_NODE_ID_PREFIX.len() + 64
        && value.starts_with(DECLARATION_NODE_ID_PREFIX)
        && value[DECLARATION_NODE_ID_PREFIX.len()..]
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_ast_node_id(value: &str) -> bool {
    value.len() == AST_NODE_ID_PREFIX.len() + 64
        && value.starts_with(AST_NODE_ID_PREFIX)
        && value[AST_NODE_ID_PREFIX.len()..]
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
    let named = fs::symlink_metadata(&path)
        .map_err(|error| format!("cannot inspect named {label}: {error}"))?;
    if !named.is_file() || named.file_type().is_symlink() || named.len() > max_bytes {
        return Err(format!(
            "{label} must be a regular non-symlink file within the {max_bytes}-byte limit"
        ));
    }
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
    let named_stamp = FileStamp::from_metadata(&named);
    let expected_stamp = FileStamp::from_metadata(&expected);
    let opened_stamp = FileStamp::from_metadata(&opened);
    if !named_stamp.same_identity(expected_stamp) || !expected_stamp.same_identity(opened_stamp) {
        return Err(format!("{label} changed while it was being opened"));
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

fn object_field(value: &Value, name: &str) -> Result<Value, String> {
    let Some(value @ Value::Dict(_)) = field(value, name)? else {
        return Err(format!("run completion field {name:?} must be an object"));
    };
    Ok(value)
}

fn unsigned_field(value: &Value, name: &str) -> Result<u64, String> {
    let Some(Value::Int(value)) = field(value, name)? else {
        return Err(format!("run completion field {name:?} must be an integer"));
    };
    u64::try_from(value).map_err(|_| format!("run completion field {name:?} must be non-negative"))
}

fn digest_field(value: &Value, name: &str) -> Result<String, String> {
    let Some(Value::Str(value)) = field(value, name)? else {
        return Err(format!("run completion field {name:?} must be a string"));
    };
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(format!(
            "run completion field {name:?} must be a lowercase SHA-256 digest"
        ));
    }
    Ok(value.to_string())
}

fn nullable_bounded_string(
    value: &Value,
    name: &str,
    max: usize,
) -> Result<Option<String>, String> {
    match field(value, name)? {
        Some(Value::None) => Ok(None),
        Some(Value::Str(value)) if value.len() <= max && !value.chars().any(char::is_control) => {
            Ok(Some(value.to_string()))
        }
        Some(Value::Str(_)) => Err(format!("run completion field {name:?} is invalid")),
        Some(_) => Err(format!(
            "run completion field {name:?} must be a string or null"
        )),
        None => Err(format!("run completion is missing field {name:?}")),
    }
}

fn completion_status(outcome: &str) -> Result<&'static str, String> {
    match outcome {
        "ok" => Ok("succeeded"),
        "cancelled" => Ok("cancelled"),
        "abandoned" => Ok("abandoned"),
        "session.unused" => Ok("unused"),
        "error" | "load.error" => Ok("failed"),
        value if value.starts_with("error: ") && value.len() > 7 => Ok("failed"),
        _ => Err(format!(
            "run completion has unsupported outcome {outcome:?}"
        )),
    }
}

fn event_string(fields: &BTreeMap<String, Value>, name: &str) -> Result<String, JournalReadError> {
    let Some(Value::Str(value)) = fields.get(name) else {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            format!("journal event field {name:?} must be a string"),
        ));
    };
    Ok(value.to_string())
}

fn optional_event_string(
    fields: &BTreeMap<String, Value>,
    name: &str,
) -> Result<Option<String>, JournalReadError> {
    match fields.get(name) {
        None => Ok(None),
        Some(Value::Str(value)) => Ok(Some(value.to_string())),
        Some(_) => Err(JournalReadError::new(
            "journal.invalid_event",
            format!("journal event field {name:?} must be a string"),
        )),
    }
}

fn optional_event_u64(
    fields: &BTreeMap<String, Value>,
    name: &str,
) -> Result<Option<u64>, JournalReadError> {
    match fields.get(name) {
        None => Ok(None),
        Some(Value::Int(value)) => u64::try_from(*value).map(Some).map_err(|_| {
            JournalReadError::new(
                "journal.invalid_event",
                format!("journal event field {name:?} must be non-negative"),
            )
        }),
        Some(_) => Err(JournalReadError::new(
            "journal.invalid_event",
            format!("journal event field {name:?} must be an integer"),
        )),
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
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

fn optional_string(value: &Value, name: &str, max_chars: usize) -> Result<Option<String>, String> {
    let Some(value) = field(value, name)? else {
        return Ok(None);
    };
    let Value::Str(text) = value else {
        return Err(format!("manifest field {name:?} must be a string"));
    };
    if text.is_empty() || text.chars().count() > max_chars {
        return Err(format!("manifest field {name:?} has an invalid length"));
    }
    Ok(Some((*text).clone()))
}

/// Manifest-declared cross-process observation identity (RT-17 correlation
/// slice): the parent run, the parent's observation circuit id, and the
/// parent's typed member node for this child.
#[derive(Clone)]
struct ParentLinkage {
    run_id: String,
    circuit_id: String,
    node_id: String,
}

struct LinkedRunPreview {
    run_id: String,
    path: PathBuf,
    linkage: ParentLinkage,
}

struct CollectedObservationRun {
    run_id: String,
    linkage: Option<ParentLinkage>,
    integrity: Value,
    observations: Vec<Value>,
}

fn valid_observation_node_id(value: &str) -> bool {
    value.strip_prefix("obs-").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Parse the optional parent observation linkage. Partial linkage is never
/// accepted: either the manifest names the parent run, circuit, and canonical
/// member node id together, or the run has no observation-level parent.
fn parse_parent_linkage(manifest: &Value) -> Result<Option<ParentLinkage>, String> {
    let circuit_id = optional_string(manifest, "parent_circuit_id", 512)?;
    let node_id = optional_string(manifest, "parent_node_id", 512)?;
    match (circuit_id, node_id) {
        (None, None) => Ok(None),
        (Some(circuit_id), Some(node_id)) => {
            let run_id = optional_string(manifest, "parent_run_id", 512)?.ok_or_else(|| {
                "manifest parent observation linkage requires parent_run_id".to_string()
            })?;
            if !valid_observation_node_id(&node_id) {
                return Err("manifest parent_node_id is not a canonical observation id".into());
            }
            Ok(Some(ParentLinkage {
                run_id,
                circuit_id,
                node_id,
            }))
        }
        _ => Err("manifest parent linkage must carry both circuit and node ids".into()),
    }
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
    pub(crate) fields: BTreeMap<String, Value>,
}

pub(crate) fn validate_event(
    text: &str,
    expected_seq: u64,
    previous_hash: [u8; 32],
) -> Result<ValidatedEvent, JournalReadError> {
    validate_event_reuse(text, expected_seq, previous_hash, &mut Vec::new())
}

fn validate_event_reuse(
    text: &str,
    expected_seq: u64,
    previous_hash: [u8; 32],
    hash_scratch: &mut Vec<u8>,
) -> Result<ValidatedEvent, JournalReadError> {
    let fields = json::parse_object_with_limits(
        text,
        json::JsonLimits {
            bytes: MAX_EVENT_LINE_BYTES,
            depth: MAX_JSON_DEPTH,
            ..json::DEFAULT_LIMITS
        },
    )
    .map_err(|error| {
        if error == "JSON document must be an object" {
            JournalReadError::new("journal.invalid_event", "journal event must be an object")
        } else if error.starts_with("JSON nesting exceeds") {
            JournalReadError::new("journal.invalid_event", error)
        } else {
            JournalReadError::new(
                "journal.invalid_json",
                format!("invalid journal JSON: {error}"),
            )
        }
    })?;
    let Some(Value::Int(seq)) = fields.get("seq") else {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event seq must be an integer",
        ));
    };
    if !(1..=MAX_SAFE_JSON_INT).contains(seq) {
        return Err(JournalReadError::new(
            "journal.invalid_event",
            "journal event seq must be a positive JSON-safe integer",
        ));
    }
    match fields.get("ts") {
        Some(Value::Int(value)) if *value >= 0 && *value as f64 <= MAX_JAVASCRIPT_EPOCH_SECONDS => {
        }
        Some(Value::Float(value))
            if value.is_finite() && (0.0..=MAX_JAVASCRIPT_EPOCH_SECONDS).contains(value) => {}
        _ => {
            return Err(JournalReadError::new(
                "journal.invalid_event",
                "journal event ts is outside the supported epoch range",
            ));
        }
    }
    let Some(Value::Str(kind)) = fields.get("kind") else {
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
    for name in ["outcome", "time", "run_id"] {
        if fields
            .get(name)
            .is_some_and(|value| !matches!(value, Value::Str(_)))
        {
            return Err(JournalReadError::new(
                "journal.invalid_event",
                format!("journal event field {name:?} must be a string"),
            ));
        }
    }
    match fields.get("events") {
        None | Some(Value::Int(0..)) => {}
        Some(Value::Int(_)) => {
            return Err(JournalReadError::new(
                "journal.invalid_event",
                "journal event field \"events\" must be non-negative",
            ));
        }
        Some(_) => {
            return Err(JournalReadError::new(
                "journal.invalid_event",
                "journal event field \"events\" must be an integer",
            ));
        }
    }
    let seq = *seq as u64;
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
    let chain_hash = verify_required_chain(text, seq, previous_hash, hash_scratch)?;
    Ok(ValidatedEvent {
        seq,
        chain_hash,
        fields,
    })
}

fn verify_required_chain(
    text: &str,
    seq: u64,
    expected_previous: [u8; 32],
    hash_scratch: &mut Vec<u8>,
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
    if actual != journal_chain_hash_reuse(&expected_previous, prefix, hash_scratch) {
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

struct BoundedLineMeta {
    consumed: usize,
    complete: bool,
}

pub(crate) fn read_bounded_line<R: BufRead>(
    reader: &mut R,
) -> Result<Option<BoundedLine>, JournalReadError> {
    let mut bytes = Vec::new();
    Ok(
        read_bounded_line_into(reader, &mut bytes)?.map(|line| BoundedLine {
            bytes,
            consumed: line.consumed,
            complete: line.complete,
        }),
    )
}

fn read_bounded_line_into<R: BufRead>(
    reader: &mut R,
    bytes: &mut Vec<u8>,
) -> Result<Option<BoundedLineMeta>, JournalReadError> {
    bytes.clear();
    let mut consumed = 0;
    loop {
        let buffer = reader.fill_buf().map_err(|error| {
            JournalReadError::new(
                "journal.io_error",
                format!("cannot read run journal: {error}"),
            )
        })?;
        if buffer.is_empty() {
            return Ok((!bytes.is_empty()).then_some(BoundedLineMeta {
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
            return Ok(Some(BoundedLineMeta {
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
    let deadline = Instant::now() + MAX_REQUEST_WALL_TIME;
    loop {
        let Some(timeout) = remaining_request_time(deadline, Instant::now()) else {
            return Err((!request.is_empty()).then_some(Response::error(
                400,
                "Bad Request",
                "request deadline exceeded",
            )));
        };
        if stream.set_read_timeout(Some(timeout)).is_err() {
            return Err(Some(Response::error(
                400,
                "Bad Request",
                "could not bound request read",
            )));
        }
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

fn remaining_request_time(deadline: Instant, now: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|remaining| !remaining.is_zero())
        .map(|remaining| remaining.min(MAX_REQUEST_IDLE_TIME))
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
        "api/lifecycle" if query.is_empty() => match run.lifecycle_bytes() {
            Ok(body) => Response::ok("application/json; charset=utf-8", body),
            Err(error) => Response::error(409, "Conflict", &error),
        },
        "api/events" => match parse_events_query(query) {
            Ok((after, limit)) => match run.events_page(after, limit) {
                Ok(body) => Response::ok("application/json; charset=utf-8", body),
                Err(error) => Response::journal_error(&error),
            },
            Err(error) => Response::error(400, "Bad Request", &error),
        },
        "api/observations" => match parse_events_query(query) {
            Ok((after, limit)) => match run.observations_page(after, limit) {
                Ok(body) => Response::ok("application/json; charset=utf-8", body),
                Err(error) => Response::journal_error(&error),
            },
            Err(error) => Response::error(400, "Bad Request", &error),
        },
        "api/observation-graph" if query.is_empty() => match run.observation_graph() {
            Ok(body) => Response::ok("application/json; charset=utf-8", body),
            Err(error) => Response::journal_error(&error),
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

fn observation_page_error(message: String) -> JournalReadError {
    JournalReadError::new("observation.invalid_page", message)
}

fn observation_event_values(event: &Value) -> Result<(bool, Vec<Value>), JournalReadError> {
    match field(event, "kind").map_err(observation_page_error)? {
        Some(Value::Str(kind)) if kind.as_str() == "observation" => {
            let observation = field(event, "observation")
                .map_err(observation_page_error)?
                .ok_or_else(|| {
                    JournalReadError::new(
                        "observation.invalid_record",
                        "observation event is missing its typed record",
                    )
                })?;
            Ok((false, vec![observation]))
        }
        Some(Value::Str(kind)) if kind.as_str() == "observation.batch" => {
            let Some(Value::List(observations)) =
                field(event, "observations").map_err(observation_page_error)?
            else {
                return Err(JournalReadError::new(
                    "observation.invalid_record",
                    "observation batch is missing its typed record array",
                ));
            };
            let observations = observations.borrow();
            if !(2..=MAX_OBSERVATION_BATCH_RECORDS).contains(&observations.len()) {
                return Err(JournalReadError::new(
                    "observation.invalid_record",
                    "observation batch has an invalid record count",
                ));
            }
            Ok((true, observations.clone()))
        }
        _ => Ok((false, Vec::new())),
    }
}

fn validated_event_observations(
    event: &ValidatedEvent,
) -> Result<(bool, Vec<Value>), JournalReadError> {
    match event.fields.get("kind") {
        Some(Value::Str(kind)) if kind.as_str() == "observation" => event
            .fields
            .get("observation")
            .cloned()
            .map(|observation| (false, vec![observation]))
            .ok_or_else(|| {
                JournalReadError::new(
                    "observation.invalid_record",
                    "observation event is missing its typed record",
                )
            }),
        Some(Value::Str(kind)) if kind.as_str() == "observation.batch" => {
            let Some(Value::List(observations)) = event.fields.get("observations") else {
                return Err(JournalReadError::new(
                    "observation.invalid_record",
                    "observation batch is missing its typed record array",
                ));
            };
            let observations = observations.borrow();
            if !(2..=MAX_OBSERVATION_BATCH_RECORDS).contains(&observations.len()) {
                return Err(JournalReadError::new(
                    "observation.invalid_record",
                    "observation batch has an invalid record count",
                ));
            }
            Ok((true, observations.clone()))
        }
        _ => Ok((false, Vec::new())),
    }
}

fn observation_cursor(observation: &Value) -> Result<u64, JournalReadError> {
    match field(observation, "cursor")
        .map_err(|message| JournalReadError::new("observation.invalid_record", message))?
    {
        Some(Value::Int(value)) => u64::try_from(value).map_err(|_| {
            JournalReadError::new(
                "observation.invalid_record",
                "observation cursor is not an exact non-negative integer",
            )
        }),
        _ => Err(JournalReadError::new(
            "observation.invalid_record",
            "observation cursor is not an exact integer",
        )),
    }
}

fn observation_run_id(observation: &Value) -> Result<String, JournalReadError> {
    match field(observation, "run_id")
        .map_err(|message| JournalReadError::new("observation.invalid_record", message))?
    {
        Some(Value::Str(value)) => Ok((*value).clone()),
        _ => Err(JournalReadError::new(
            "observation.invalid_record",
            "observation run id is not a string",
        )),
    }
}

fn page_u64(value: &Value, name: &str) -> Result<u64, JournalReadError> {
    match field(value, name).map_err(observation_page_error)? {
        Some(Value::Int(value)) => u64::try_from(value).map_err(|_| {
            JournalReadError::new(
                "observation.invalid_page",
                format!("page field {name:?} must be non-negative"),
            )
        }),
        _ => Err(JournalReadError::new(
            "observation.invalid_page",
            format!("page field {name:?} must be an integer"),
        )),
    }
}

fn page_bool(value: &Value, name: &str) -> Result<bool, JournalReadError> {
    match field(value, name).map_err(observation_page_error)? {
        Some(Value::Bool(value)) => Ok(value),
        _ => Err(JournalReadError::new(
            "observation.invalid_page",
            format!("page field {name:?} must be a boolean"),
        )),
    }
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
    use crate::observation::{
        stable_id, ObservationPayload, ObservationRecord, OBSERVATION_SCHEMA,
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn manifest(id: &str) -> String {
        format!(
            "{{\"schema\":\"{MANIFEST_SCHEMA}\",\"event_schema\":\"{EVENT_SCHEMA}\",\"integrity\":{{\"schema\":\"{JOURNAL_INTEGRITY_SCHEMA}\",\"algorithm\":\"sha256\",\"chain\":\"required\",\"seed\":\"{JOURNAL_CHAIN_DOMAIN}\"}},\"run_id\":\"{id}\",\"journal_level\":\"standard\",\"project\":\"fixture\",\"started_at\":\"2026-07-10T00:00:00.000Z\",\"journal_path\":\"journal.jsonl\"}}"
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
        let mut journal = Journal::new_pending(&root, "fixture", RunContext::default()).unwrap();
        journal.set_level(JournalLevel::Audit);
        journal.publish(None).unwrap();
        journal.run_start("fixture", "test");
        journal.record("probe", &[("payload", payload.to_string())]);
        journal.finish("ok").unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        drop(journal);
        run_dir
    }

    fn low_detail_journal(level: JournalLevel) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-low-detail-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new_pending(&root, "fixture", RunContext::default()).unwrap();
        journal.set_level(level);
        journal.publish(None).unwrap();
        journal.record("probe", &[("payload", "sealed".into())]);
        journal.finish("ok").unwrap();
        journal.path.parent().unwrap().to_path_buf()
    }

    fn typed_observation_journal() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-observation-producer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new_pending(&root, "fixture", RunContext::default()).unwrap();
        journal.publish(None).unwrap();
        journal.run_start("fixture", "test");
        let node = stable_id("node", &["fixture"]);
        journal
            .record_observations(
                "circuit-fixture",
                None,
                [
                    (
                        ObservationPayload::Redacted,
                        ObservationRecord::Node {
                            node_id: node.clone(),
                            node_kind: "circuit",
                            title: "fixture circuit".into(),
                            parent_id: None,
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: node.clone(),
                            status: "pending",
                            reason: String::new(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: node.clone(),
                            status: "running",
                            reason: String::new(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Budget {
                            node_id: node.clone(),
                            resource: "agents",
                            used: 1,
                            limit: 1,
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
                            node_id: node,
                            status: "complete",
                            reason: String::new(),
                        },
                    ),
                ],
            )
            .unwrap();
        journal
            .record_observation(
                "circuit-fixture",
                None,
                ObservationPayload::None,
                ObservationRecord::Gap {
                    reason: "fixture gap".into(),
                    lost_records: 1,
                },
            )
            .unwrap();
        journal.finish("ok").unwrap();
        journal.path.parent().unwrap().to_path_buf()
    }

    fn linked_child_journal() -> (PathBuf, String) {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-child-linkage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let parent_node = stable_id("agent", &["parent-member"]);
        let mut journal = Journal::new_pending(
            &root,
            "fixture",
            RunContext::child_observed("run-parent", "track-1", "circuit-parent", &parent_node),
        )
        .unwrap();
        journal.publish(None).unwrap();
        journal.run_start("fixture", "test");
        let node = stable_id("gate", &["linked-child"]);
        journal
            .record_observations(
                "circuit-child",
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
                            node_id: node,
                            outcome: "passed".into(),
                        },
                    ),
                ],
            )
            .unwrap();
        journal.finish("ok").unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        drop(journal);
        (run_dir, parent_node)
    }

    #[test]
    fn observation_page_carries_manifest_parent_linkage() {
        let (run_dir, parent_node) = linked_child_journal();
        let run = DebugRun::open(&run_dir).unwrap();
        let page = String::from_utf8(run.observations_page(0, 10).unwrap()).unwrap();
        assert!(page.contains(
            "\"parent_linkage\":{\"run_id\":\"run-parent\",\"circuit_id\":\"circuit-parent\""
        ));
        assert!(page.contains(&format!("\"node_id\":\"{parent_node}\"")));
        fs::remove_dir_all(run_dir).unwrap();

        let root_dir = typed_observation_journal();
        let run = DebugRun::open(&root_dir).unwrap();
        let page = String::from_utf8(run.observations_page(0, 1).unwrap()).unwrap();
        assert!(page.contains("\"parent_linkage\":null"));
        fs::remove_dir_all(root_dir).unwrap();
    }

    #[test]
    fn stripped_manifest_linkage_fails_closed_against_stamped_events() {
        let (run_dir, parent_node) = linked_child_journal();
        let manifest_path = run_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        let stripped = manifest
            .replace(",\"parent_circuit_id\":\"circuit-parent\"", "")
            .replace(&format!(",\"parent_node_id\":\"{parent_node}\""), "");
        assert_ne!(manifest, stripped, "fixture manifest must carry linkage");
        fs::write(&manifest_path, stripped).unwrap();
        // A sealed run is already protected by the completion manifest pin;
        // the event-level check defends the live/unsealed serving mode.
        fs::remove_file(run_dir.join(RUN_COMPLETION_PATH)).unwrap();
        let run = DebugRun::open(&run_dir).unwrap();
        let error = run.observations_page(0, 10).unwrap_err();
        assert_eq!(error.kind, "observation.linkage_mismatch");
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn forged_manifest_linkage_fails_closed_against_unstamped_events() {
        let root_dir = typed_observation_journal();
        let manifest_path = root_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        let node = stable_id("agent", &["forged"]);
        let forged = manifest.replace(
            "\"run_id\":",
            &format!(
                "\"parent_run_id\":\"run-x\",\"parent_circuit_id\":\"circuit-x\",\"parent_node_id\":\"{node}\",\"run_id\":"
            ),
        );
        assert_ne!(
            manifest, forged,
            "fixture manifest must gain forged linkage"
        );
        fs::write(&manifest_path, forged).unwrap();
        fs::remove_file(root_dir.join(RUN_COMPLETION_PATH)).unwrap();
        let run = DebugRun::open(&root_dir).unwrap();
        let error = run.observations_page(0, 10).unwrap_err();
        assert_eq!(error.kind, "observation.linkage_mismatch");
        fs::remove_dir_all(root_dir).unwrap();
    }

    #[test]
    fn partial_manifest_linkage_is_rejected_at_open() {
        let (run_dir, parent_node) = linked_child_journal();
        let manifest_path = run_dir.join("manifest.json");
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        let partial = manifest.replace(&format!(",\"parent_node_id\":\"{parent_node}\""), "");
        assert_ne!(manifest, partial, "fixture manifest must carry linkage");
        fs::write(&manifest_path, partial).unwrap();
        fs::remove_file(run_dir.join(RUN_COMPLETION_PATH)).unwrap();
        let error = match DebugRun::open(&run_dir) {
            Ok(_) => panic!("partial manifest linkage must be rejected at open"),
            Err(error) => error,
        };
        assert!(
            error.contains("parent linkage must carry both circuit and node ids"),
            "{error}"
        );
        fs::remove_dir_all(run_dir).unwrap();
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

    fn sealed_link_fixture(
        modules: Option<Vec<(String, String, sema_core::ast::Module)>>,
        fields: &[(&str, String)],
    ) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "sema-debug-link-producer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let mut journal = if let Some(modules) = modules.as_ref() {
            Journal::new_with_sources(&root, "fixture", RunContext::default(), modules).unwrap()
        } else {
            Journal::new(&root, "fixture", RunContext::default()).unwrap()
        };
        journal.run_start("fixture", "test");
        journal.record("linked", fields);
        journal.finish("ok").unwrap();
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        drop(journal);
        (root, run_dir)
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

    fn ast_node_id_for_module(index: &[u8], module: &str) -> String {
        let index = std::str::from_utf8(index).unwrap();
        let module_marker = format!("\"module_id\":\"{module}\"");
        let module_offset = index.find(&module_marker).unwrap();
        index[module_offset..]
            .split("\"ast_nodes\":[{\"node_id\":\"")
            .nth(1)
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
    fn observation_endpoint_projects_chained_cursor_pages_without_raw_payloads() {
        let run_dir = typed_observation_journal();
        let run = DebugRun::open(&run_dir).unwrap();
        let first = String::from_utf8(run.observations_page(0, 1).unwrap()).unwrap();
        assert!(first.contains(&format!("\"schema\":\"{OBSERVATION_PAGE_SCHEMA}\"")));
        assert!(first.contains("\"observations\":[]"));
        assert!(first.contains("\"next_after\":1"));
        let second = String::from_utf8(run.observations_page(1, 1).unwrap()).unwrap();
        assert!(second.contains("\"type\":\"node\""));
        assert!(second.contains("\"policy\":\"redacted\""));
        assert!(second.contains("\"cursor\":1"));
        assert!(second.contains("\"cursor\":6"));
        assert!(second.contains("\"next_after\":2"));
        assert!(!second.contains("secret"));
        let third = String::from_utf8(run.observations_page(2, 1).unwrap()).unwrap();
        assert!(third.contains("\"type\":\"gap\""));
        assert!(third.contains("\"cursor\":7"));
        assert!(third.contains("\"next_after\":3"));
        let target = authorized("/api/observations?after=1&limit=1");
        let (response, _) = handle_request(&run, &request("GET", &target, ""), 7777, TOKEN);
        assert_eq!(response.status, 200);
        assert!(String::from_utf8(response.body)
            .unwrap()
            .contains("\"type\":\"node\""));
    }

    #[test]
    fn every_event_validates_optional_lifecycle_field_types() {
        for (field, expected) in [
            ("\"time\":7", "field \"time\" must be a string"),
            ("\"run_id\":false", "field \"run_id\" must be a string"),
            ("\"outcome\":[]", "field \"outcome\" must be a string"),
            ("\"events\":-1", "field \"events\" must be non-negative"),
            ("\"events\":\"2\"", "field \"events\" must be an integer"),
        ] {
            let first = event(1, "run.start");
            let middle = format!("{{\"seq\":2,\"ts\":2.0,\"kind\":\"decision\",{field}}}");
            let last = event(3, "run.end");
            let (_, run) = fixture(&format!("{first}\n{middle}\n{last}\n"));
            let error = run.scan_events(|_, _| Ok(())).err().unwrap();
            assert_eq!(error.kind, "journal.invalid_event");
            assert!(error.message.contains(expected), "{}", error.message);
        }
    }

    #[test]
    fn producer_maximum_body_remains_inspectable_with_a_verified_chain() {
        let body_overhead = "\"kind\":\"probe\",\"payload\":\"".len() + 1;
        let payload = "x".repeat(MAX_EVENT_BODY_BYTES - body_overhead);
        let run_dir = audit_journal(&payload);
        let lines = fs::read_to_string(run_dir.join("journal.jsonl")).unwrap();
        let longest = lines.lines().map(str::len).max().unwrap();
        assert!(longest > MAX_EVENT_BODY_BYTES);
        assert!(longest <= MAX_EVENT_LINE_BYTES);

        let run = DebugRun::open(&run_dir).unwrap();
        let page = String::from_utf8(run.events_page(0, 10).unwrap()).unwrap();
        assert!(page.contains("\"kind\":\"probe\""));
        assert!(page.contains("\"chain\":\"sha256_verified\""));
    }

    #[test]
    fn unsealed_runs_are_partial_and_cannot_become_replay_evidence() {
        let run_dir = audit_journal("interrupted");
        fs::remove_file(run_dir.join(RUN_COMPLETION_PATH)).unwrap();
        let run = DebugRun::open(&run_dir).unwrap();
        let lifecycle = String::from_utf8(run.lifecycle_bytes().unwrap()).unwrap();
        assert!(lifecycle.contains("\"state\":\"unsealed\""));
        assert!(lifecycle.contains("\"evidence\":\"partial_prefix_only\""));
        assert!(run
            .require_completion()
            .unwrap_err()
            .contains("journal.incomplete"));
        let error = crate::replay::run_evidence_digest(&run_dir).unwrap_err();
        assert!(error.contains("journal.incomplete"), "{error}");
        fs::remove_dir_all(
            run_dir
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn corrupt_completion_seals_fail_closed_at_open() {
        let run_dir = audit_journal("sealed");
        let path = run_dir.join(RUN_COMPLETION_PATH);
        let completion = fs::read_to_string(&path).unwrap();
        let digest = completion.split("\"sha256\":\"").nth(1).unwrap();
        let first = digest.chars().next().unwrap();
        let replacement = if first == '0' { '1' } else { '0' };
        fs::write(
            &path,
            completion.replacen(
                &format!("\"sha256\":\"{first}"),
                &format!("\"sha256\":\"{replacement}"),
                1,
            ),
        )
        .unwrap();
        let error = DebugRun::open(&run_dir).err().unwrap();
        assert!(error.contains("manifest pin does not match"), "{error}");
        fs::remove_dir_all(
            run_dir
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn completion_cannot_relabel_manifest_level_or_unrecorded_outcome() {
        let audit_dir = audit_journal("sealed");
        let audit_path = audit_dir.join(RUN_COMPLETION_PATH);
        let audit = fs::read_to_string(&audit_path).unwrap();
        fs::write(
            &audit_path,
            audit.replace(
                "\"journal_level\":\"audit\"",
                "\"journal_level\":\"standard\"",
            ),
        )
        .unwrap();
        let error = DebugRun::open(&audit_dir).err().unwrap();
        assert!(error.contains("journal level does not match"), "{error}");

        let off_dir = low_detail_journal(JournalLevel::Off);
        let off_path = off_dir.join(RUN_COMPLETION_PATH);
        let off = fs::read_to_string(&off_path).unwrap();
        assert!(off.contains("\"status\":\"unrecorded\",\"outcome\":null"));
        let off_run = DebugRun::open(&off_dir).unwrap();
        let lifecycle = String::from_utf8(off_run.lifecycle_bytes().unwrap()).unwrap();
        assert!(lifecycle.contains("\"journal_level\":\"off\""));
        assert!(lifecycle.contains("\"replayable\":false"));
        assert!(!lifecycle.contains("\"status\":\"succeeded\""));
        assert!(off_run.require_replayable_completion().is_err());
        drop(off_run);
        fs::write(
            &off_path,
            off.replace("\"outcome\":null", "\"outcome\":\"ok\""),
        )
        .unwrap();
        let error = DebugRun::open(&off_dir).err().unwrap();
        assert!(
            error.contains("must not assert an unrecorded outcome"),
            "{error}"
        );
    }

    #[test]
    fn cached_completion_and_every_sealed_page_revalidate_exact_artifacts() {
        let completion_dir = audit_journal("sealed");
        let completion_run = DebugRun::open(&completion_dir).unwrap();
        let completion_path = completion_dir.join(RUN_COMPLETION_PATH);
        let completion = fs::read_to_string(&completion_path).unwrap();
        fs::write(
            &completion_path,
            completion.replace("\"status\":\"succeeded\"", "\"status\":\"abandoned\""),
        )
        .unwrap();
        let error = completion_run.lifecycle_bytes().unwrap_err();
        assert!(error.contains("completion changed"), "{error}");

        let append_dir = audit_journal("sealed");
        let append_run = DebugRun::open(&append_dir).unwrap();
        OpenOptions::new()
            .append(true)
            .open(append_dir.join("journal.jsonl"))
            .unwrap()
            .write_all(b"\n")
            .unwrap();
        assert_eq!(
            append_run.events_page(0, 10).unwrap_err().kind,
            "journal.completed_file_changed"
        );

        let rewrite_dir = audit_journal("sealed");
        let rewrite_run = DebugRun::open(&rewrite_dir).unwrap();
        let journal_path = rewrite_dir.join("journal.jsonl");
        let content = fs::read_to_string(&journal_path).unwrap();
        let bodies = content
            .lines()
            .map(|line| {
                let marker = line.rfind(",\"prev\":\"").unwrap();
                format!("{}}}", &line[..marker])
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replace("sealed", "mutate")
            + "\n";
        let rewritten = chain_journal(&bodies);
        assert_eq!(rewritten.len(), content.len());
        fs::write(&journal_path, rewritten).unwrap();
        assert_eq!(
            rewrite_run.events_page(0, 10).unwrap_err().kind,
            "journal.completed_file_changed"
        );

        let interleave_dir = audit_journal("sealed");
        let interleave_run = DebugRun::open(&interleave_dir).unwrap();
        let journal_path = interleave_dir.join("journal.jsonl");
        let content = fs::read_to_string(&journal_path).unwrap();
        let bodies = content
            .lines()
            .map(|line| {
                let marker = line.rfind(",\"prev\":\"").unwrap();
                format!("{}}}", &line[..marker])
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replace("sealed", "mutate")
            + "\n";
        let rewritten = chain_journal(&bodies);
        assert_eq!(rewritten.len(), content.len());
        let original = content.clone();
        match interleave_run.events_page_with_interleave_hook(0, 10, move || {
            fs::write(&journal_path, rewritten).unwrap();
            fs::write(journal_path, original).unwrap();
        }) {
            Ok(page) => {
                let page = String::from_utf8(page).unwrap();
                assert!(page.contains("sealed"));
                assert!(!page.contains("mutate"));
            }
            Err(error) => assert!(matches!(
                error.kind,
                "journal.file_changed" | "journal.completed_file_changed"
            )),
        }
    }

    #[cfg(unix)]
    #[test]
    fn sealed_pages_reuse_the_completion_scan_cache() {
        let run_dir = audit_journal("cached-page");
        let run = DebugRun::open(&run_dir).unwrap();
        assert_eq!(run.sealed_cache_counts(), (1, 0, 1));

        let first = String::from_utf8(run.events_page(0, 1).unwrap()).unwrap();
        let second = String::from_utf8(run.events_page(1, 10).unwrap()).unwrap();
        assert!(first.contains("\"kind\":\"run.start\""));
        assert!(second.contains("cached-page"));
        assert_eq!(run.sealed_cache_counts(), (1, 2, 1));
    }

    #[test]
    fn sealed_full_digest_fallback_rejects_before_an_oversized_scan() {
        let run_dir = audit_journal("fallback-cap");
        let run = DebugRun::open(&run_dir).unwrap();
        let seal = run.refresh_completion().unwrap().unwrap();
        let mut journal = run.journal.lock().unwrap();

        let error = run
            .sealed_events_page_full_scan_locked(
                &mut journal,
                &seal,
                0,
                1,
                seal.journal_bytes.saturating_sub(1) as usize,
                None,
            )
            .unwrap_err();
        assert_eq!(error.kind, "journal.scan_limit_exceeded");
        assert_eq!(journal.full_digest_scans, 0);

        let complete = String::from_utf8(
            run.sealed_events_page_full_scan_locked(
                &mut journal,
                &seal,
                0,
                1,
                seal.journal_bytes as usize,
                None,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(complete.contains("\"kind\":\"run.start\""));
        assert!(complete.contains("\"scan_truncated\":false"));
        assert_eq!(journal.full_digest_scans, 1);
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
    fn real_check_producers_link_to_validated_pinned_ast_nodes() {
        let root = loader_project(
            "linked-check-events",
            Some("[journal]\nsource_capture = true\n[engine]\ndeterministic = true\n"),
            "def main() -> None !{}:\n    check 2 * 3 == 6\n    check semantics(\"stable\", threshold=0.0)\n",
        );
        let outcome = crate::loader::run_project(&root).unwrap();
        let run_dir = outcome.journal_path.parent().unwrap();
        let run = DebugRun::open(run_dir).unwrap();
        let page = String::from_utf8(run.events_page(0, 100).unwrap()).unwrap();
        assert_eq!(page.matches("\"kind\":\"check\"").count(), 2);
        assert_eq!(page.matches("\"source_id\":\"source-").count(), 2);
        assert_eq!(page.matches("\"node_id\":\"ast-").count(), 2);
        drop(run);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sealed_replay_rejects_every_invalid_node_link_shape() {
        let source = "def main():\n    return 1\n";
        let other = "def other():\n    return 2\n";
        let modules = vec![
            ("main".into(), source.into(), parser::parse(source).unwrap()),
            ("other".into(), other.into(), parser::parse(other).unwrap()),
        ];
        let (index_root, _, index_run) = snapshot_fixture_modules(modules.clone());
        let index = String::from_utf8(index_run.source_index().unwrap()).unwrap();
        let source_id = source_id_for_module(index.as_bytes(), "main");
        let other_node_id = ast_node_id_for_module(index.as_bytes(), "other");
        drop(index_run);
        fs::remove_dir_all(index_root).unwrap();
        for fields in [
            vec![("source_id", source_id.clone())],
            vec![
                ("source_id", source_id.clone()),
                ("node_id", format!("ast-{}", "0".repeat(64))),
            ],
            vec![
                ("source_id", source_id.clone()),
                ("node_id", other_node_id.clone()),
            ],
        ] {
            let (root, run_dir) = sealed_link_fixture(Some(modules.clone()), &fields);
            assert!(DebugRun::open(&run_dir)
                .err()
                .unwrap()
                .contains("journal.invalid_node_link"));
            assert!(crate::replay::run_evidence_digest(&run_dir)
                .unwrap_err()
                .contains("journal.invalid_node_link"));
            fs::remove_dir_all(root).unwrap();
        }

        let fields = vec![
            ("source_id", format!("source-{}", "1".repeat(64))),
            ("node_id", format!("ast-{}", "2".repeat(64))),
        ];
        let (root, run_dir) = sealed_link_fixture(None, &fields);
        assert!(DebugRun::open(&run_dir)
            .err()
            .unwrap()
            .contains("journal.invalid_node_link"));
        assert!(crate::replay::run_evidence_digest(&run_dir)
            .unwrap_err()
            .contains("journal.invalid_node_link"));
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
    fn embedded_debug_ui_tracks_the_runtime_snapshot_contract() {
        for token in [
            SOURCE_SNAPSHOT_SCHEMA,
            EXECUTION_PROVENANCE_SCHEMA,
            DECLARATION_NODE_ID_DOMAIN,
            DECLARATION_AST_DIGEST_DOMAIN,
            AST_NODE_ID_DOMAIN,
            AST_NODE_DIGEST_DOMAIN,
            "declaration_ast_sha256",
            "ast_node_sha256",
            "node_id",
            "origin",
        ] {
            assert!(APP_JS.contains(token), "embedded UI is missing {token:?}");
        }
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

    #[test]
    fn repinned_index_cannot_forge_declaration_node_or_ast_identity() {
        let (node_root, node_dir, node_run) = snapshot_fixture("def main():\n    return 1\n");
        drop(node_run);
        let index_path = node_dir.join(SOURCE_INDEX_PATH);
        let index = fs::read_to_string(&index_path).unwrap();
        let marker = "\"node_id\":\"node-";
        let start = index.find(marker).unwrap() + marker.len();
        let mut forged = index.clone();
        forged.replace_range(start..start + 64, &"0".repeat(64));
        fs::write(&index_path, forged).unwrap();
        repin_source_index(&node_dir);
        let error = DebugRun::open(&node_dir).err().unwrap();
        assert!(error.contains("node id"), "{error}");
        fs::remove_dir_all(node_root).unwrap();

        let (ast_root, ast_dir, ast_run) = snapshot_fixture("def main():\n    return 1\n");
        drop(ast_run);
        let index_path = ast_dir.join(SOURCE_INDEX_PATH);
        let index = fs::read_to_string(&index_path).unwrap();
        let marker = "\"declaration_ast_sha256\":\"";
        let start = index.find(marker).unwrap() + marker.len();
        let mut forged = index.clone();
        forged.replace_range(start..start + 64, &"0".repeat(64));
        fs::write(&index_path, forged).unwrap();
        repin_source_index(&ast_dir);
        let error = DebugRun::open(&ast_dir).err().unwrap();
        assert!(error.contains("declaration-AST digest"), "{error}");
        fs::remove_dir_all(ast_root).unwrap();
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
                "parser-build-digest",
                |manifest| manifest.replacen(&parser_build_digest(), &"0".repeat(64), 1),
                "unsupported build_source_sha256",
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
    fn rejects_event_ast_links_without_a_matching_pinned_snapshot() {
        let linked = format!(
            "{{\"seq\":1,\"ts\":1.0,\"kind\":\"linked\",\"source_id\":\"{}{}\",\"node_id\":\"{}{}\"}}\n",
            SOURCE_ID_PREFIX,
            "0".repeat(64),
            AST_NODE_ID_PREFIX,
            "1".repeat(64),
        );
        let (run_dir, run) = fixture(&linked);
        let error = run.events_page(0, 10).unwrap_err();
        assert_eq!(error.kind, "journal.invalid_node_link");
        drop(run);
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn rejects_modified_audit_content_previous_links_and_hashes() {
        let content_dir = audit_journal("before");
        let content_path = content_dir.join("journal.jsonl");
        let content = fs::read_to_string(&content_path).unwrap();
        fs::write(&content_path, content.replacen("before", "mutate", 1)).unwrap();
        assert!(DebugRun::open(&content_dir)
            .err()
            .unwrap()
            .contains("journal.chain_hash_mismatch"));

        let previous_dir = audit_journal("stable");
        mutate_second_chain_digit(&previous_dir.join("journal.jsonl"), "\"prev\":\"");
        assert!(DebugRun::open(&previous_dir)
            .err()
            .unwrap()
            .contains("journal.chain_previous_mismatch"));

        let hash_dir = audit_journal("stable");
        mutate_second_chain_digit(&hash_dir.join("journal.jsonl"), "\"hash\":\"");
        assert!(DebugRun::open(&hash_dir)
            .err()
            .unwrap()
            .contains("journal.chain_hash_mismatch"));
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
    fn typed_observation_cursor_checkpoint_rejects_cross_page_gap() {
        let id = format!("run-debug-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let run_dir = fixture_base().join(&id);
        let _ = fs::remove_dir_all(&run_dir);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("manifest.json"), manifest(&id)).unwrap();
        let node = stable_id("node", &["cross-page"]);
        let observation = |seq: u64, cursor: u64| {
            format!(
                "{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"observation\",\"observation\":{{\"schema\":\"{OBSERVATION_SCHEMA}\",\"cursor\":{cursor},\"run_id\":\"{id}\",\"circuit_id\":\"circuit-cross-page\",\"source_id\":null,\"ast_node_id\":null,\"payload\":{{\"policy\":\"none\",\"algorithm\":\"none\",\"sha256\":null}},\"record\":{{\"type\":\"node\",\"node_id\":\"{node}\",\"node_kind\":\"agent\",\"title\":\"cross page\",\"parent_id\":null,\"role\":null,\"attempt\":1}}}}}}"
            )
        };
        let padding = "x".repeat(200 * 1024);
        let mut events = vec![event(1, "run.start"), observation(2, 1)];
        events.extend((3..=8).map(|seq| {
            format!(
                "{{\"seq\":{seq},\"ts\":{seq}.0,\"kind\":\"filler\",\"payload\":\"{padding}\"}}"
            )
        }));
        events.push(observation(9, 3));
        fs::write(
            run_dir.join("journal.jsonl"),
            chain_journal(&(events.join("\n") + "\n")),
        )
        .unwrap();
        let run = DebugRun::open(&run_dir).unwrap();
        run.events_page_with_scan_limit(0, 8, 2 * 1024 * 1024)
            .unwrap();
        assert!(run
            .journal
            .lock()
            .unwrap()
            .checkpoints
            .iter()
            .any(|checkpoint| checkpoint.observation_cursor == 1));

        let error = run.events_page(8, 1).unwrap_err();
        assert_eq!(error.kind, "observation.invalid_record");
        assert!(error.message.contains("must equal 2"), "{error}");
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
            "/api/observations",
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
    fn unauthenticated_request_read_has_an_absolute_deadline() {
        let now = Instant::now();
        assert_eq!(remaining_request_time(now, now), None);
        assert_eq!(
            remaining_request_time(now + Duration::from_secs(30), now),
            Some(MAX_REQUEST_IDLE_TIME)
        );
    }

    #[test]
    fn event_object_map_matches_generic_json_and_rejects_adversarial_inputs() {
        let previous = journal_chain_seed();
        let (line, expected_hash) = chain_line(
            r#"{"seq":1,"ts":1.0,"kind":"nested","nested":{"$sema.codec":1,"$sema.type":"int","$sema.value":"9223372036854775808"},"items":[true,{"x":"y"}]}"#,
            previous,
        );
        let event = validate_event(&line, 1, previous).unwrap();
        assert_eq!(event.chain_hash, expected_hash);
        let Value::Dict(generic) = json::parse(&line).unwrap() else {
            panic!("generic event parser did not return an object");
        };
        let generic = generic.borrow();
        assert_eq!(event.fields.len(), generic.len());
        for (key, value) in &event.fields {
            assert!(generic.get(key).is_some_and(|other| other.eq_val(value)));
        }

        for input in ["[]", "null", "1", r#""text""#] {
            let non_object = validate_event(input, 1, previous).err().unwrap();
            assert_eq!(non_object.kind, "journal.invalid_event");
            assert_eq!(non_object.message, "journal event must be an object");
        }
        for input in [
            r#"{"seq":1,"seq":1,"ts":1.0,"kind":"bad"}"#,
            r#"{"seq":1,"ts":1.0,"kind":"bad","nested":{"$sema.unknown":1}}"#,
            "[] trailing",
            "1x",
            r#""unterminated"#,
        ] {
            let error = validate_event(input, 1, previous).err().unwrap();
            assert_eq!(error.kind, "journal.invalid_json");
        }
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
            let error = held_run.events_page(0, 10).unwrap_err();
            assert_eq!(error.kind, "journal.file_replaced");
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
        let first_source = audit_journal("first");
        let second_source = audit_journal("second");
        let interrupted_source = audit_journal("newer-interrupted");
        fs::remove_file(interrupted_source.join(RUN_COMPLETION_PATH)).unwrap();
        let first = runs.join(first_source.file_name().unwrap());
        let second = runs.join(second_source.file_name().unwrap());
        let interrupted = runs.join(interrupted_source.file_name().unwrap());
        fs::rename(first_source, &first).unwrap();
        fs::rename(second_source, &second).unwrap();
        fs::rename(interrupted_source, &interrupted).unwrap();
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

    #[test]
    fn latest_run_uses_newest_claimed_completion_without_older_fallback() {
        let project = std::env::temp_dir().join(format!(
            "sema-debug-latest-order-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let runs = project.join(".sema/runs");
        fs::create_dir_all(&runs).unwrap();
        let older_source = audit_journal("older");
        let newer_source = audit_journal("newer");
        let older_root = older_source.ancestors().nth(3).unwrap().to_path_buf();
        let newer_root = newer_source.ancestors().nth(3).unwrap().to_path_buf();
        let older = runs.join(older_source.file_name().unwrap());
        let newer = runs.join(newer_source.file_name().unwrap());
        assert!(newer.file_name() > older.file_name());
        fs::rename(&older_source, &older).unwrap();
        fs::rename(&newer_source, &newer).unwrap();
        let older_completion = older.join(RUN_COMPLETION_PATH);
        let content = fs::read_to_string(&older_completion).unwrap();
        fs::write(
            &older_completion,
            content.replace("\"status\":\"succeeded\"", "\"status\":\"abandoned\""),
        )
        .unwrap();

        assert_eq!(
            latest_debug_run(&project).unwrap(),
            fs::canonicalize(&newer).unwrap()
        );

        let newer_completion = newer.join(RUN_COMPLETION_PATH);
        let content = fs::read_to_string(&newer_completion).unwrap();
        fs::write(
            &newer_completion,
            content.replace("\"status\":\"succeeded\"", "\"status\":\"abandoned\""),
        )
        .unwrap();
        let error = latest_debug_run(&project).unwrap_err();
        assert!(error.contains("status does not match"), "{error}");
        fs::remove_dir_all(project).unwrap();
        fs::remove_dir_all(older_root).unwrap();
        fs::remove_dir_all(newer_root).unwrap();
    }

    #[test]
    fn latest_run_never_skips_missing_artifacts_in_newest_completion_claim() {
        for missing in ["manifest.json", "journal.jsonl"] {
            let project = std::env::temp_dir().join(format!(
                "sema-debug-latest-missing-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let runs = project.join(".sema/runs");
            fs::create_dir_all(&runs).unwrap();
            let older_source = audit_journal("older-valid");
            let newer_source = audit_journal("newer-broken");
            let older_root = older_source.ancestors().nth(3).unwrap().to_path_buf();
            let newer_root = newer_source.ancestors().nth(3).unwrap().to_path_buf();
            let older = runs.join(older_source.file_name().unwrap());
            let newer = runs.join(newer_source.file_name().unwrap());
            assert!(newer.file_name() > older.file_name());
            fs::rename(&older_source, older).unwrap();
            fs::rename(&newer_source, &newer).unwrap();
            fs::remove_file(newer.join(missing)).unwrap();

            let error = latest_debug_run(&project).unwrap_err();
            assert!(error.contains("newest claimed-complete run"), "{error}");
            assert!(
                error.contains("missing its bound manifest or journal"),
                "{error}"
            );
            fs::remove_dir_all(project).unwrap();
            fs::remove_dir_all(older_root).unwrap();
            fs::remove_dir_all(newer_root).unwrap();
        }
    }
}
