//! Authenticated external run anchors and bounded local run retention.
//!
//! Anchors are deterministic identities over already-verified terminal run
//! artifacts. They are written create-only into an operator-owned directory
//! outside the project and authenticated with a private HMAC key. Local
//! retention is two-stage: eligible runs move atomically into an authenticated
//! quarantine, remain recoverable for a bounded grace period, then purge.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(unix)]
use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::hmac;
use sha2::{Digest, Sha256};

use crate::debug_web::{validated_journal_anchor_material, JournalAnchorMaterial};
use crate::journal::RUN_WRITER_LEASE_PATH;
use crate::json;
use crate::value::Value;

const ANCHOR_SCHEMA: &str = "sema.journal-anchor/v1";
const QUARANTINE_SCHEMA: &str = "sema.run-quarantine/v1";
const MAX_AUTH_RECORD_BYTES: u64 = 64 * 1024;
const MAX_KEY_BYTES: u64 = 1024;
const MIN_KEY_BYTES: usize = 32;
const MAX_RUNS: usize = 100_000;
const MAX_TREE_ENTRIES: usize = 1_000_000;
const MAX_TREE_DEPTH: usize = 64;
const SECONDS_PER_DAY: u64 = 86_400;
pub const DEFAULT_ORPHAN_GRACE_SECONDS: u64 = SECONDS_PER_DAY;
pub const DEFAULT_RECOVERY_GRACE_SECONDS: u64 = 7 * SECONDS_PER_DAY;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalAnchorReport {
    pub run_id: String,
    pub anchor_path: PathBuf,
    pub anchor_sha256: String,
    pub retention_until_epoch: u64,
    pub created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunLifecycleOptions {
    pub apply: bool,
    pub now_epoch: u64,
    pub orphan_grace_seconds: u64,
    pub recovery_grace_seconds: u64,
}

impl RunLifecycleOptions {
    pub fn current(apply: bool) -> Result<Self, String> {
        Ok(Self {
            apply,
            now_epoch: now_epoch()?,
            orphan_grace_seconds: DEFAULT_ORPHAN_GRACE_SECONDS,
            recovery_grace_seconds: DEFAULT_RECOVERY_GRACE_SECONDS,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunLifecycleReport {
    pub apply: bool,
    pub retained: usize,
    pub unanchored: usize,
    pub quarantine_planned: usize,
    pub quarantined: usize,
    pub purge_planned: usize,
    pub purged: usize,
    pub actions: Vec<String>,
}

#[derive(Clone, Debug)]
struct AnchorState {
    retention_until_epoch: u64,
    sha256: String,
}

#[derive(Clone, Debug)]
struct QuarantineState {
    run_id: String,
    reason: String,
    quarantined_at_epoch: u64,
    purge_after_epoch: u64,
    anchor_sha256: Option<String>,
}

#[derive(Clone, Debug)]
struct QuarantinePlan {
    run_id: String,
    source: PathBuf,
    reason: String,
    anchor_sha256: Option<String>,
}

#[derive(Clone, Debug)]
struct AuthKey {
    bytes: Vec<u8>,
    id: String,
}

#[derive(Clone, Debug, Default)]
struct QuarantineInventory {
    directories: BTreeMap<String, PathBuf>,
    records: BTreeMap<String, QuarantineState>,
    recoveries: BTreeMap<String, QuarantineState>,
}

struct RunStoreLock {
    file: File,
}

#[cfg(unix)]
impl Drop for RunStoreLock {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // Closing only this FD leaves the lock held by any descriptor inherited
        // during a concurrent child launch. End the operation's lock explicitly.
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub fn anchor_journal_run(
    run_dir: &Path,
    anchor_dir: &Path,
    key_file: &Path,
) -> Result<JournalAnchorReport, String> {
    let (run_dir, project_root) = validate_run_location(run_dir)?;
    let anchor_dir = validate_external_private_directory(anchor_dir, &project_root, "anchor")?;
    let key = load_auth_key(key_file, &project_root)?;
    let material = validated_journal_anchor_material(&run_dir)?;
    let path = anchor_path(&anchor_dir, &material.run_id)?;
    if path_exists(&path)? {
        let state = verify_anchor(&path, &key, &material)?;
        return Ok(JournalAnchorReport {
            run_id: material.run_id,
            anchor_path: path,
            anchor_sha256: state.sha256,
            retention_until_epoch: state.retention_until_epoch,
            created: false,
        });
    }

    let anchored_at_epoch = now_epoch()?;
    let retention_seconds = u64::from(material.retention_days)
        .checked_mul(SECONDS_PER_DAY)
        .ok_or_else(|| "journal retention interval overflowed".to_string())?;
    let retention_until_epoch = anchored_at_epoch
        .checked_add(retention_seconds)
        .ok_or_else(|| "journal retention deadline overflowed".to_string())?;
    let payload = anchor_payload(&material, anchored_at_epoch, retention_until_epoch)?;
    let record = authenticated_record(ANCHOR_SCHEMA, payload, &key)?;
    let created = publish_create_only(&path, record.as_bytes())?;
    let state = verify_anchor(&path, &key, &material)?;
    sync_directory(&anchor_dir)?;
    Ok(JournalAnchorReport {
        run_id: material.run_id,
        anchor_path: path,
        anchor_sha256: state.sha256,
        retention_until_epoch: state.retention_until_epoch,
        created,
    })
}

pub fn maintain_journal_runs(
    project_root: &Path,
    anchor_dir: &Path,
    key_file: &Path,
    options: RunLifecycleOptions,
) -> Result<RunLifecycleReport, String> {
    if options.orphan_grace_seconds == 0 || options.recovery_grace_seconds == 0 {
        return Err("journal lifecycle grace periods must be positive".into());
    }
    let (project_root, state_root, runs_root) = validate_project_store(project_root)?;
    let _store_lock = lock_run_store(&state_root)?;
    let anchor_dir = validate_external_private_directory(anchor_dir, &project_root, "anchor")?;
    let key = load_auth_key(key_file, &project_root)?;
    let quarantine_root = state_root.join("run-quarantine");
    let active_runs = scan_run_directories(&runs_root)?;
    let QuarantineInventory {
        directories: quarantine_dirs,
        records: quarantine_records,
        recoveries: recovery_records,
    } = scan_quarantine(&quarantine_root, &key)?;

    for run_id in quarantine_dirs.keys() {
        if active_runs.contains_key(run_id) {
            return Err(format!(
                "run {run_id} exists in both active and quarantine stores"
            ));
        }
        if !quarantine_records.contains_key(run_id) && !recovery_records.contains_key(run_id) {
            return Err(format!(
                "quarantined run {run_id} has no authenticated quarantine or recovery record"
            ));
        }
    }
    for run_id in recovery_records.keys() {
        if quarantine_records.contains_key(run_id) {
            return Err(format!(
                "run {run_id} has both quarantine and recovery records"
            ));
        }
        let active = active_runs.contains_key(run_id);
        let quarantined = quarantine_dirs.contains_key(run_id);
        if active == quarantined {
            return Err(format!(
                "prepared recovery for {run_id} must have exactly one run directory"
            ));
        }
    }

    let mut report = RunLifecycleReport {
        apply: options.apply,
        ..RunLifecycleReport::default()
    };
    let mut plans = Vec::new();
    let prepared = quarantine_records
        .keys()
        .filter(|run_id| !quarantine_dirs.contains_key(*run_id))
        .cloned()
        .collect::<BTreeSet<_>>();
    for run_id in recovery_records.keys() {
        report.retained += 1;
        report.actions.push(format!(
            "retain {run_id}: authenticated recovery is prepared"
        ));
    }

    for (run_id, run_dir) in &active_runs {
        if run_writer_is_active(run_dir)? {
            report.retained += 1;
            report
                .actions
                .push(format!("retain {run_id}: run writer lease is active"));
            continue;
        }
        if recovery_records.contains_key(run_id) {
            continue;
        }
        if let Some(record) = quarantine_records.get(run_id) {
            if !prepared.contains(run_id) {
                return Err(format!(
                    "run {run_id} has an inconsistent quarantine record"
                ));
            }
            plans.push(QuarantinePlan {
                run_id: run_id.clone(),
                source: run_dir.clone(),
                reason: record.reason.clone(),
                anchor_sha256: record.anchor_sha256.clone(),
            });
            report.quarantine_planned += 1;
            report.actions.push(format!(
                "quarantine {run_id}: resume prepared {}",
                record.reason
            ));
            continue;
        }

        let completion = run_dir.join("completion.json");
        if path_exists(&completion)? {
            let material = validated_journal_anchor_material(run_dir)?;
            let path = anchor_path(&anchor_dir, run_id)?;
            if !path_exists(&path)? {
                report.unanchored += 1;
                report.actions.push(format!(
                    "retain {run_id}: authenticated external anchor missing"
                ));
                continue;
            }
            let anchor = verify_anchor(&path, &key, &material)?;
            if options.now_epoch >= anchor.retention_until_epoch {
                plans.push(QuarantinePlan {
                    run_id: run_id.clone(),
                    source: run_dir.clone(),
                    reason: "retention-expired".into(),
                    anchor_sha256: Some(anchor.sha256),
                });
                report.quarantine_planned += 1;
                report.actions.push(format!(
                    "quarantine {run_id}: authenticated retention deadline reached"
                ));
            } else {
                report.retained += 1;
                report.actions.push(format!(
                    "retain {run_id}: authenticated until {}",
                    anchor.retention_until_epoch
                ));
            }
        } else {
            let modified = run_activity_epoch(run_dir)?;
            let reclaim_at = modified
                .checked_add(options.orphan_grace_seconds)
                .ok_or_else(|| format!("orphan deadline overflowed for {run_id}"))?;
            if options.now_epoch >= reclaim_at {
                plans.push(QuarantinePlan {
                    run_id: run_id.clone(),
                    source: run_dir.clone(),
                    reason: "orphan-incomplete".into(),
                    anchor_sha256: None,
                });
                report.quarantine_planned += 1;
                report.actions.push(format!(
                    "quarantine {run_id}: incomplete run exceeded grace"
                ));
            } else {
                report.retained += 1;
                report.actions.push(format!(
                    "retain {run_id}: incomplete run remains inside grace"
                ));
            }
        }
    }

    for (run_id, record) in &quarantine_records {
        if active_runs.contains_key(run_id) {
            continue;
        }
        match quarantine_dirs.get(run_id) {
            Some(_) if options.now_epoch >= record.purge_after_epoch => {
                report.purge_planned += 1;
                report.actions.push(format!(
                    "purge {run_id}: authenticated recovery grace elapsed"
                ));
            }
            Some(_) => {
                report.retained += 1;
                report.actions.push(format!(
                    "retain quarantine {run_id}: recoverable until {}",
                    record.purge_after_epoch
                ));
            }
            None if options.now_epoch >= record.purge_after_epoch => {
                report.purge_planned += 1;
                report
                    .actions
                    .push(format!("finalize purge {run_id}: tree already absent"));
            }
            None => {
                return Err(format!(
                    "quarantine record for {run_id} has neither active nor quarantined run"
                ));
            }
        }
    }

    if !options.apply {
        return Ok(report);
    }

    ensure_private_directory(&quarantine_root)?;
    for plan in plans {
        let record_path = quarantine_record_path(&quarantine_root, &plan.run_id)?;
        let target = quarantine_root.join(&plan.run_id);
        if !path_exists(&record_path)? {
            let purge_after_epoch = options
                .now_epoch
                .checked_add(options.recovery_grace_seconds)
                .ok_or_else(|| format!("recovery deadline overflowed for {}", plan.run_id))?;
            let state = QuarantineState {
                run_id: plan.run_id.clone(),
                reason: plan.reason.clone(),
                quarantined_at_epoch: options.now_epoch,
                purge_after_epoch,
                anchor_sha256: plan.anchor_sha256.clone(),
            };
            let record =
                authenticated_record(QUARANTINE_SCHEMA, quarantine_payload(&state)?, &key)?;
            publish_create_only(&record_path, record.as_bytes())?;
            sync_directory(&quarantine_root)?;
        } else {
            let state = verify_quarantine_record(&record_path, &key)?;
            if state.run_id != plan.run_id
                || state.reason != plan.reason
                || state.anchor_sha256 != plan.anchor_sha256
            {
                return Err(format!(
                    "prepared quarantine record for {} does not match the planned action",
                    plan.run_id
                ));
            }
        }
        if path_exists(&target)? {
            return Err(format!(
                "quarantine target already exists for {}",
                plan.run_id
            ));
        }
        fs::rename(&plan.source, &target).map_err(|error| {
            format!(
                "cannot quarantine run {} from {} to {}: {error}",
                plan.run_id,
                plan.source.display(),
                target.display()
            )
        })?;
        sync_directory(&runs_root)?;
        sync_directory(&quarantine_root)?;
        report.quarantined += 1;
    }

    for (run_id, record) in quarantine_records {
        if options.now_epoch < record.purge_after_epoch || active_runs.contains_key(&run_id) {
            continue;
        }
        let directory = quarantine_dirs.get(&run_id);
        if let Some(directory) = directory {
            remove_tree_bounded(directory)?;
        }
        let record_path = quarantine_record_path(&quarantine_root, &run_id)?;
        if path_exists(&record_path)? {
            fs::remove_file(&record_path).map_err(|error| {
                format!(
                    "cannot remove quarantine record {}: {error}",
                    record_path.display()
                )
            })?;
        }
        sync_directory(&quarantine_root)?;
        report.purged += 1;
    }
    Ok(report)
}

pub fn recover_quarantined_run(
    project_root: &Path,
    key_file: &Path,
    run_id: &str,
) -> Result<PathBuf, String> {
    validate_run_id(run_id)?;
    let (project_root, state_root, runs_root) = validate_project_store(project_root)?;
    let _store_lock = lock_run_store(&state_root)?;
    let key = load_auth_key(key_file, &project_root)?;
    let quarantine_root = state_root.join("run-quarantine");
    let record_path = quarantine_record_path(&quarantine_root, run_id)?;
    let recovery_path = recovery_record_path(&quarantine_root, run_id)?;
    let record = if path_exists(&recovery_path)? {
        if path_exists(&record_path)? {
            return Err(format!(
                "run {run_id} has both quarantine and recovery records"
            ));
        }
        verify_quarantine_record(&recovery_path, &key)?
    } else {
        let record = verify_quarantine_record(&record_path, &key)?;
        fs::rename(&record_path, &recovery_path).map_err(|error| {
            format!(
                "cannot prepare recovery record {}: {error}",
                recovery_path.display()
            )
        })?;
        sync_directory(&quarantine_root)?;
        record
    };
    if record.run_id != run_id {
        return Err("quarantine recovery record names a different run".into());
    }
    let source = quarantine_root.join(run_id);
    let target = runs_root.join(run_id);
    let source_exists = path_exists(&source)?;
    let target_exists = path_exists(&target)?;
    match (source_exists, target_exists) {
        (true, false) => {
            fs::rename(&source, &target).map_err(|error| {
                format!(
                    "cannot recover run {run_id} from {} to {}: {error}",
                    source.display(),
                    target.display()
                )
            })?;
        }
        (false, true) => {}
        (true, true) => {
            return Err(format!(
                "cannot recover {run_id}: active and quarantined directories both exist"
            ));
        }
        (false, false) => return Err(format!("quarantined run {run_id} has already been purged")),
    }
    fs::remove_file(&recovery_path).map_err(|error| {
        format!(
            "cannot remove completed recovery record {}: {error}",
            recovery_path.display()
        )
    })?;
    sync_directory(&runs_root)?;
    sync_directory(&quarantine_root)?;
    Ok(target)
}

fn anchor_payload(
    material: &JournalAnchorMaterial,
    anchored_at_epoch: u64,
    retention_until_epoch: u64,
) -> Result<Value, String> {
    Ok(object([
        ("anchored_at_epoch", integer(anchored_at_epoch)?),
        ("completion_bytes", integer(material.completion_bytes)?),
        (
            "completion_sha256",
            Value::str(material.completion_sha256.clone()),
        ),
        (
            "finished_at",
            optional_string(material.finished_at.as_deref()),
        ),
        ("journal_bytes", integer(material.journal_bytes)?),
        ("journal_events", integer(material.journal_events)?),
        (
            "journal_final_hash",
            Value::str(material.journal_final_hash.clone()),
        ),
        ("journal_level", Value::str(material.journal_level.clone())),
        (
            "journal_sha256",
            Value::str(material.journal_sha256.clone()),
        ),
        ("manifest_bytes", integer(material.manifest_bytes)?),
        (
            "manifest_sha256",
            Value::str(material.manifest_sha256.clone()),
        ),
        ("outcome", optional_string(material.outcome.as_deref())),
        ("project", Value::str(material.project.clone())),
        (
            "retention_days",
            integer(u64::from(material.retention_days))?,
        ),
        ("retention_until_epoch", integer(retention_until_epoch)?),
        ("run_id", Value::str(material.run_id.clone())),
        ("started_at", Value::str(material.started_at.clone())),
        ("status", Value::str(material.status.clone())),
    ]))
}

fn quarantine_payload(state: &QuarantineState) -> Result<Value, String> {
    Ok(object([
        (
            "anchor_sha256",
            optional_string(state.anchor_sha256.as_deref()),
        ),
        ("purge_after_epoch", integer(state.purge_after_epoch)?),
        ("quarantined_at_epoch", integer(state.quarantined_at_epoch)?),
        ("reason", Value::str(state.reason.clone())),
        ("run_id", Value::str(state.run_id.clone())),
    ]))
}

fn verify_anchor(
    path: &Path,
    key: &AuthKey,
    material: &JournalAnchorMaterial,
) -> Result<AnchorState, String> {
    let (payload, sha256) = verify_authenticated_record(path, ANCHOR_SCHEMA, key)?;
    exact_fields(
        &payload,
        &[
            "anchored_at_epoch",
            "completion_bytes",
            "completion_sha256",
            "finished_at",
            "journal_bytes",
            "journal_events",
            "journal_final_hash",
            "journal_level",
            "journal_sha256",
            "manifest_bytes",
            "manifest_sha256",
            "outcome",
            "project",
            "retention_days",
            "retention_until_epoch",
            "run_id",
            "started_at",
            "status",
        ],
        "journal anchor payload",
    )?;
    let anchored_at_epoch = unsigned(&payload, "anchored_at_epoch")?;
    let retention_until_epoch = unsigned(&payload, "retention_until_epoch")?;
    let retention_seconds = u64::from(material.retention_days)
        .checked_mul(SECONDS_PER_DAY)
        .ok_or_else(|| "journal retention interval overflowed".to_string())?;
    if anchored_at_epoch.checked_add(retention_seconds) != Some(retention_until_epoch) {
        return Err("journal anchor retention deadline is inconsistent".into());
    }
    for (name, expected) in [
        ("run_id", material.run_id.as_str()),
        ("project", material.project.as_str()),
        ("started_at", material.started_at.as_str()),
        ("status", material.status.as_str()),
        ("journal_level", material.journal_level.as_str()),
        ("manifest_sha256", material.manifest_sha256.as_str()),
        ("journal_sha256", material.journal_sha256.as_str()),
        ("journal_final_hash", material.journal_final_hash.as_str()),
        ("completion_sha256", material.completion_sha256.as_str()),
    ] {
        if text(&payload, name)? != expected {
            return Err(format!(
                "journal anchor {name} does not match the sealed run"
            ));
        }
    }
    for (name, expected) in [
        ("manifest_bytes", material.manifest_bytes),
        ("journal_bytes", material.journal_bytes),
        ("journal_events", material.journal_events),
        ("completion_bytes", material.completion_bytes),
        ("retention_days", u64::from(material.retention_days)),
    ] {
        if unsigned(&payload, name)? != expected {
            return Err(format!(
                "journal anchor {name} does not match the sealed run"
            ));
        }
    }
    if optional_text(&payload, "outcome")?.as_deref() != material.outcome.as_deref()
        || optional_text(&payload, "finished_at")?.as_deref() != material.finished_at.as_deref()
    {
        return Err("journal anchor terminal identity does not match the sealed run".into());
    }
    Ok(AnchorState {
        retention_until_epoch,
        sha256,
    })
}

fn verify_quarantine_record(path: &Path, key: &AuthKey) -> Result<QuarantineState, String> {
    let (payload, _) = verify_authenticated_record(path, QUARANTINE_SCHEMA, key)?;
    exact_fields(
        &payload,
        &[
            "anchor_sha256",
            "purge_after_epoch",
            "quarantined_at_epoch",
            "reason",
            "run_id",
        ],
        "run quarantine payload",
    )?;
    let run_id = text(&payload, "run_id")?;
    validate_run_id(&run_id)?;
    let reason = text(&payload, "reason")?;
    if !matches!(reason.as_str(), "retention-expired" | "orphan-incomplete") {
        return Err("run quarantine reason is unsupported".into());
    }
    let quarantined_at_epoch = unsigned(&payload, "quarantined_at_epoch")?;
    let purge_after_epoch = unsigned(&payload, "purge_after_epoch")?;
    if purge_after_epoch <= quarantined_at_epoch {
        return Err("run quarantine recovery deadline is invalid".into());
    }
    let anchor_sha256 = optional_text(&payload, "anchor_sha256")?;
    match (&reason[..], &anchor_sha256) {
        ("retention-expired", Some(digest)) => validate_digest(digest, "quarantine anchor")?,
        ("orphan-incomplete", None) => {}
        _ => return Err("run quarantine anchor identity does not match its reason".into()),
    }
    Ok(QuarantineState {
        run_id,
        reason,
        quarantined_at_epoch,
        purge_after_epoch,
        anchor_sha256,
    })
}

fn authenticated_record(schema: &str, payload: Value, key: &AuthKey) -> Result<String, String> {
    let payload_bytes = encode(&payload)?;
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, &key.bytes);
    let tag = hex(hmac::sign(&signing_key, payload_bytes.as_bytes()).as_ref());
    let auth = object([
        ("algorithm", Value::str("hmac-sha256")),
        ("key_id", Value::str(key.id.clone())),
        ("tag", Value::str(tag)),
    ]);
    let record = object([
        ("auth", auth),
        ("payload", payload),
        ("schema", Value::str(schema)),
    ]);
    let mut encoded = encode(&record)?;
    encoded.push('\n');
    if encoded.len() as u64 > MAX_AUTH_RECORD_BYTES {
        return Err("authenticated journal lifecycle record is too large".into());
    }
    Ok(encoded)
}

fn verify_authenticated_record(
    path: &Path,
    schema: &str,
    key: &AuthKey,
) -> Result<(Value, String), String> {
    let bytes = read_private_file(path, MAX_AUTH_RECORD_BYTES, "authenticated record")?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| format!("authenticated record {} is not UTF-8", path.display()))?;
    let record = json::parse(text)
        .map_err(|error| format!("invalid authenticated record {}: {error}", path.display()))?;
    exact_fields(
        &record,
        &["auth", "payload", "schema"],
        "authenticated record",
    )?;
    if text_field(&record, "schema")? != schema {
        return Err(format!(
            "authenticated record {} has the wrong schema",
            path.display()
        ));
    }
    let payload = object_value(&record, "payload")?;
    let auth = object_value(&record, "auth")?;
    exact_fields(
        &auth,
        &["algorithm", "key_id", "tag"],
        "record authentication",
    )?;
    if text_field(&auth, "algorithm")? != "hmac-sha256" {
        return Err("journal lifecycle authentication algorithm is unsupported".into());
    }
    if text_field(&auth, "key_id")? != key.id {
        return Err("journal lifecycle record was authenticated by a different key".into());
    }
    let tag = decode_hex(&text_field(&auth, "tag")?, 32, "authentication tag")?;
    let payload_bytes = encode(&payload)?;
    let signing_key = hmac::Key::new(hmac::HMAC_SHA256, &key.bytes);
    hmac::verify(&signing_key, payload_bytes.as_bytes(), &tag)
        .map_err(|_| "journal lifecycle authentication failed".to_string())?;
    Ok((payload, hex(&Sha256::digest(&bytes))))
}

fn scan_run_directories(root: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut runs = BTreeMap::new();
    for entry in bounded_directory(root, MAX_RUNS, "run store")? {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "run store entry name is not UTF-8".to_string())?;
        validate_run_id(&name)?;
        let metadata = fs::symlink_metadata(entry.path())
            .map_err(|error| format!("cannot inspect run {name}: {error}"))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(format!("run store entry {name} must be a real directory"));
        }
        runs.insert(name, entry.path());
    }
    Ok(runs)
}

fn scan_quarantine(root: &Path, key: &AuthKey) -> Result<QuarantineInventory, String> {
    if !path_exists(root)? {
        return Ok(QuarantineInventory::default());
    }
    validate_private_directory(root, "run quarantine")?;
    let mut directories = BTreeMap::new();
    let mut records = BTreeMap::new();
    let mut recoveries = BTreeMap::new();
    for entry in bounded_directory(root, MAX_RUNS * 2, "run quarantine")? {
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "run quarantine entry name is not UTF-8".to_string())?;
        if name.starts_with('.') {
            continue;
        }
        let metadata = fs::symlink_metadata(entry.path())
            .map_err(|error| format!("cannot inspect quarantine entry {name}: {error}"))?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            validate_run_id(&name)?;
            directories.insert(name, entry.path());
            continue;
        }
        let (run_id, recovering) = if let Some(run_id) = name.strip_suffix(".quarantine.json") {
            (run_id, false)
        } else if let Some(run_id) = name.strip_suffix(".recovering.json") {
            (run_id, true)
        } else {
            return Err(format!("unexpected run quarantine entry {name}"));
        };
        validate_run_id(run_id)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!("quarantine record {name} must be a regular file"));
        }
        let record = verify_quarantine_record(&entry.path(), key)?;
        if record.run_id != run_id {
            return Err(format!(
                "quarantine record filename does not match {run_id}"
            ));
        }
        if recovering {
            recoveries.insert(run_id.to_string(), record);
        } else {
            records.insert(run_id.to_string(), record);
        }
    }
    Ok(QuarantineInventory {
        directories,
        records,
        recoveries,
    })
}

fn validate_run_location(run_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let run_dir = fs::canonicalize(run_dir).map_err(|error| {
        format!(
            "cannot resolve run directory {}: {error}",
            run_dir.display()
        )
    })?;
    let runs = run_dir
        .parent()
        .ok_or_else(|| "run directory has no run-store parent".to_string())?;
    let state = runs
        .parent()
        .ok_or_else(|| "run store has no state-directory parent".to_string())?;
    let project = state
        .parent()
        .ok_or_else(|| "state directory has no project parent".to_string())?;
    if runs.file_name().and_then(|name| name.to_str()) != Some("runs")
        || state.file_name().and_then(|name| name.to_str()) != Some(".sema")
    {
        return Err("run directory must be inside <project>/.sema/runs".into());
    }
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "run directory name is not UTF-8".to_string())?;
    validate_run_id(run_id)?;
    let project = project.to_path_buf();
    Ok((run_dir, project))
}

fn validate_project_store(project_root: &Path) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let project_root = fs::canonicalize(project_root).map_err(|error| {
        format!(
            "cannot resolve journal lifecycle project {}: {error}",
            project_root.display()
        )
    })?;
    let metadata = fs::symlink_metadata(&project_root)
        .map_err(|error| format!("cannot inspect journal lifecycle project: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("journal lifecycle project must be a real directory".into());
    }
    let state_root = project_root.join(".sema");
    let runs_root = state_root.join("runs");
    require_real_directory(&state_root, "Sema state")?;
    require_real_directory(&runs_root, "run store")?;
    Ok((project_root, state_root, runs_root))
}

fn validate_external_private_directory(
    directory: &Path,
    project_root: &Path,
    label: &str,
) -> Result<PathBuf, String> {
    let directory = fs::canonicalize(directory).map_err(|error| {
        format!(
            "cannot resolve external {label} directory {}: {error}",
            directory.display()
        )
    })?;
    if directory.starts_with(project_root) {
        return Err(format!(
            "external {label} directory must be outside the project"
        ));
    }
    validate_private_directory(&directory, &format!("external {label}"))?;
    Ok(directory)
}

fn load_auth_key(path: &Path, project_root: &Path) -> Result<AuthKey, String> {
    let resolved = fs::canonicalize(path).map_err(|error| {
        format!(
            "cannot resolve journal anchor key {}: {error}",
            path.display()
        )
    })?;
    if resolved.starts_with(project_root) {
        return Err("journal anchor key must be stored outside the project".into());
    }
    let mut bytes = read_private_file(&resolved, MAX_KEY_BYTES, "journal anchor key")?;
    if bytes.last() == Some(&b'\n')
        && bytes[..bytes.len() - 1].iter().all(u8::is_ascii_hexdigit)
        && bytes.len() == 65
    {
        bytes.pop();
    }
    let hex_key = std::str::from_utf8(&bytes).ok().filter(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    });
    let bytes = if let Some(hex_key) = hex_key {
        decode_hex(hex_key, 32, "journal anchor key")?
    } else {
        bytes
    };
    if !(MIN_KEY_BYTES..=MAX_KEY_BYTES as usize).contains(&bytes.len()) {
        return Err(format!(
            "journal anchor key must contain {MIN_KEY_BYTES}..={MAX_KEY_BYTES} bytes"
        ));
    }
    Ok(AuthKey {
        id: hex(&Sha256::digest(&bytes)),
        bytes,
    })
}

fn validate_private_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot inspect {label} directory {}: {error}",
            path.display()
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!("{label} path must be a real directory"));
    }
    validate_private_metadata(&metadata, label, true)
}

fn ensure_private_directory(path: &Path) -> Result<(), String> {
    if !path_exists(path)? {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder.create(path).map_err(|error| {
                format!(
                    "cannot create private directory {}: {error}",
                    path.display()
                )
            })?;
        }
        #[cfg(not(unix))]
        {
            return Err(
                "private journal lifecycle directories are unavailable on this platform".into(),
            );
        }
    }
    validate_private_directory(path, "journal lifecycle")
}

#[cfg(unix)]
fn lock_run_store(state_root: &Path) -> Result<RunStoreLock, String> {
    use std::os::fd::AsRawFd;

    let file = File::open(state_root).map_err(|error| {
        format!(
            "cannot open Sema state lock {}: {error}",
            state_root.display()
        )
    })?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        Ok(RunStoreLock { file })
    } else {
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::WouldBlock {
            Err("another run lifecycle operation is active".into())
        } else {
            Err(format!(
                "cannot lock Sema state directory {}: {error}",
                state_root.display()
            ))
        }
    }
}

#[cfg(not(unix))]
fn lock_run_store(_state_root: &Path) -> Result<RunStoreLock, String> {
    Err("run lifecycle locking is unavailable on this platform".into())
}

#[cfg(unix)]
fn validate_private_metadata(
    metadata: &fs::Metadata,
    label: &str,
    directory: bool,
) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let expected = unsafe { libc::geteuid() };
    if metadata.uid() != expected {
        return Err(format!("{label} must be owned by the current user"));
    }
    if metadata.mode() & 0o077 != 0 {
        return Err(format!("{label} must not grant group or other permissions"));
    }
    if directory && metadata.mode() & 0o700 == 0 {
        return Err(format!("{label} directory is not owner-accessible"));
    }
    Ok(())
}

#[cfg(not(unix))]
fn validate_private_metadata(
    _metadata: &fs::Metadata,
    _label: &str,
    _directory: bool,
) -> Result<(), String> {
    Err("private journal lifecycle ACL validation is unavailable on this platform".into())
}

fn read_private_file(path: &Path, max: u64, label: &str) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(path)
            .map_err(|error| format!("cannot open {label} {}: {error}", path.display()))?
    };
    #[cfg(not(unix))]
    let mut file = {
        return Err(format!(
            "secure {label} file opening is unavailable on this platform"
        ));
    };
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot inspect open {label} {}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.len() > max {
        return Err(format!(
            "{label} must be a regular file of at most {max} bytes"
        ));
    }
    validate_private_metadata(&metadata, label, false)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    Read::by_ref(&mut file)
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read {label} {}: {error}", path.display()))?;
    if bytes.len() as u64 > max {
        return Err(format!("{label} exceeds the {max}-byte limit"));
    }
    if bytes.len() as u64 != metadata.len() {
        return Err(format!("{label} changed while it was read"));
    }
    Ok(bytes)
}

fn publish_create_only(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    #[cfg(not(unix))]
    {
        let _ = (path, bytes);
        return Err("create-only authenticated records are unavailable on this platform".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let parent = path
            .parent()
            .ok_or_else(|| "authenticated record has no parent directory".to_string())?;
        let mut temporary = tempfile::Builder::new()
            .prefix(".journal-lifecycle-")
            .tempfile_in(parent)
            .map_err(|error| {
                format!(
                    "cannot create staged authenticated record in {}: {error}",
                    parent.display()
                )
            })?;
        temporary
            .as_file_mut()
            .write_all(bytes)
            .and_then(|()| temporary.as_file_mut().flush())
            .map_err(|error| {
                format!(
                    "cannot write staged authenticated record {}: {error}",
                    temporary.path().display()
                )
            })?;
        fs::set_permissions(temporary.path(), fs::Permissions::from_mode(0o400)).map_err(
            |error| {
                format!(
                    "cannot secure staged authenticated record {}: {error}",
                    temporary.path().display()
                )
            },
        )?;
        temporary.as_file().sync_all().map_err(|error| {
            format!(
                "cannot persist staged authenticated record {}: {error}",
                temporary.path().display()
            )
        })?;
        let created = match fs::hard_link(temporary.path(), path) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(error) => {
                return Err(format!(
                    "cannot publish authenticated record {}: {error}",
                    path.display()
                ));
            }
        };
        let temporary_path = temporary.path().to_path_buf();
        temporary.close().map_err(|error| {
            format!(
                "cannot remove staged authenticated record {}: {error}",
                temporary_path.display()
            )
        })?;
        sync_directory(parent)?;
        Ok(created)
    }
}

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct DirectoryIdentity {
    device: libc::dev_t,
    inode: libc::ino_t,
}

#[cfg(unix)]
enum PurgeEntry {
    Directory {
        name: CString,
        identity: DirectoryIdentity,
        entries: Vec<PurgeEntry>,
    },
    Leaf(CString),
}

#[cfg(unix)]
struct DirectoryStream(*mut libc::DIR);

#[cfg(unix)]
impl Drop for DirectoryStream {
    fn drop(&mut self) {
        unsafe {
            libc::closedir(self.0);
        }
    }
}
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn clear_readdir_errno() {
    unsafe {
        *readdir_errno_location() = 0;
    }
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn readdir_error() -> Option<std::io::Error> {
    let code = unsafe { *readdir_errno_location() };
    (code != 0).then(|| std::io::Error::from_raw_os_error(code))
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn clear_readdir_errno() {}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn readdir_error() -> Option<std::io::Error> {
    Some(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "bounded purge directory enumeration is unavailable on this Unix platform",
    ))
}

#[cfg(target_os = "linux")]
unsafe fn readdir_errno_location() -> *mut libc::c_int {
    unsafe { libc::__errno_location() }
}

#[cfg(target_os = "macos")]
unsafe fn readdir_errno_location() -> *mut libc::c_int {
    unsafe { libc::__error() }
}

#[cfg(unix)]
fn remove_tree_bounded(root: &Path) -> Result<(), String> {
    let parent = root
        .parent()
        .ok_or_else(|| "journal lifecycle purge root has no parent".to_string())?;
    let name = CString::new(
        root.file_name()
            .ok_or_else(|| "journal lifecycle purge root has no file name".to_string())?
            .as_bytes(),
    )
    .map_err(|_| "journal lifecycle purge root contains a NUL byte".to_string())?;
    let parent_directory = open_directory(parent, "purge parent")?;
    let Some(root_directory) =
        open_directory_at(parent_directory.as_raw_fd(), &name, root, "purge root")?
    else {
        return Ok(());
    };
    let identity = directory_identity(&root_directory, root)?;
    let mut count = 0_usize;
    let snapshot = snapshot_purge_directory(&root_directory, root, identity.device, 0, &mut count)?;
    drop(root_directory);
    delete_purge_directory(
        parent_directory.as_raw_fd(),
        &name,
        root,
        identity,
        &snapshot,
    )
}

#[cfg(not(unix))]
fn remove_tree_bounded(_root: &Path) -> Result<(), String> {
    Err("bounded journal lifecycle purge is unavailable on this platform".into())
}

#[cfg(unix)]
fn snapshot_purge_directory(
    directory: &File,
    display_path: &Path,
    device: libc::dev_t,
    depth: usize,
    count: &mut usize,
) -> Result<Vec<PurgeEntry>, String> {
    let names = directory_names(directory.as_raw_fd(), display_path, count)?;
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        let child_path = display_path.join(OsStr::from_bytes(name.as_bytes()));
        let Some(is_directory) = entry_is_directory(directory.as_raw_fd(), &name, &child_path)?
        else {
            continue;
        };
        if !is_directory {
            entries.push(PurgeEntry::Leaf(name));
            continue;
        }
        if depth >= MAX_TREE_DEPTH {
            return Err(format!(
                "journal lifecycle purge exceeds the {MAX_TREE_DEPTH}-level depth limit"
            ));
        }
        let Some(child) =
            open_directory_at(directory.as_raw_fd(), &name, &child_path, "purge directory")?
        else {
            continue;
        };
        let identity = directory_identity(&child, &child_path)?;
        if identity.device != device {
            return Err(format!(
                "journal lifecycle purge refuses cross-device directory {}",
                child_path.display()
            ));
        }
        let children = snapshot_purge_directory(&child, &child_path, device, depth + 1, count)?;
        entries.push(PurgeEntry::Directory {
            name,
            identity,
            entries: children,
        });
    }
    Ok(entries)
}

#[cfg(unix)]
fn delete_purge_directory(
    parent: RawFd,
    name: &CStr,
    display_path: &Path,
    identity: DirectoryIdentity,
    snapshot: &[PurgeEntry],
) -> Result<(), String> {
    let Some(directory) = open_directory_at(parent, name, display_path, "purge directory")? else {
        return Ok(());
    };
    if directory_identity(&directory, display_path)? != identity {
        return Err(format!(
            "journal lifecycle purge refuses replaced directory {}",
            display_path.display()
        ));
    }
    for entry in snapshot {
        match entry {
            PurgeEntry::Leaf(name) => {
                let child_path = display_path.join(OsStr::from_bytes(name.as_bytes()));
                unlink_at(directory.as_raw_fd(), name, &child_path, 0)?;
            }
            PurgeEntry::Directory {
                name,
                identity,
                entries,
            } => {
                let child_path = display_path.join(OsStr::from_bytes(name.as_bytes()));
                delete_purge_directory(
                    directory.as_raw_fd(),
                    name,
                    &child_path,
                    *identity,
                    entries,
                )?;
            }
        }
    }
    drop(directory);
    unlink_at(parent, name, display_path, libc::AT_REMOVEDIR)
}

#[cfg(unix)]
fn open_directory(path: &Path, label: &str) -> Result<File, String> {
    let path_bytes = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| format!("{label} path contains a NUL byte"))?;
    let descriptor = unsafe {
        libc::open(
            path_bytes.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if descriptor < 0 {
        return Err(format!(
            "cannot open {label} {} without following symlinks: {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

#[cfg(unix)]
fn open_directory_at(
    parent: RawFd,
    name: &CStr,
    display_path: &Path,
    label: &str,
) -> Result<Option<File>, String> {
    let descriptor = unsafe {
        libc::openat(
            parent,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if descriptor >= 0 {
        return Ok(Some(unsafe { File::from_raw_fd(descriptor) }));
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::NotFound {
        return Ok(None);
    }
    Err(format!(
        "cannot open {label} {} without following symlinks: {error}",
        display_path.display()
    ))
}

#[cfg(unix)]
fn directory_identity(directory: &File, display_path: &Path) -> Result<DirectoryIdentity, String> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(directory.as_raw_fd(), metadata.as_mut_ptr()) } != 0 {
        return Err(format!(
            "cannot inspect open purge directory {}: {}",
            display_path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let metadata = unsafe { metadata.assume_init() };
    Ok(DirectoryIdentity {
        device: metadata.st_dev,
        inode: metadata.st_ino,
    })
}

#[cfg(unix)]
fn entry_is_directory(
    parent: RawFd,
    name: &CStr,
    display_path: &Path,
) -> Result<Option<bool>, String> {
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent,
            name.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } == 0
    {
        let mode = unsafe { metadata.assume_init() }.st_mode;
        return Ok(Some(mode & libc::S_IFMT == libc::S_IFDIR));
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::NotFound {
        return Ok(None);
    }
    Err(format!(
        "cannot inspect purge entry {}: {error}",
        display_path.display()
    ))
}

#[cfg(unix)]
fn directory_names(
    directory: RawFd,
    display_path: &Path,
    count: &mut usize,
) -> Result<Vec<CString>, String> {
    let duplicate = unsafe { libc::dup(directory) };
    if duplicate < 0 {
        return Err(format!(
            "cannot duplicate purge directory {}: {}",
            display_path.display(),
            std::io::Error::last_os_error()
        ));
    }
    let stream = unsafe { libc::fdopendir(duplicate) };
    if stream.is_null() {
        let error = std::io::Error::last_os_error();
        unsafe {
            libc::close(duplicate);
        }
        return Err(format!(
            "cannot enumerate purge directory {}: {error}",
            display_path.display()
        ));
    }
    let stream = DirectoryStream(stream);
    let mut names = Vec::new();
    loop {
        clear_readdir_errno();
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            if let Some(error) = readdir_error() {
                return Err(format!(
                    "cannot enumerate purge directory {}: {error}",
                    display_path.display()
                ));
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        if *count >= MAX_TREE_ENTRIES {
            return Err(format!(
                "journal lifecycle purge exceeds {MAX_TREE_ENTRIES} entries"
            ));
        }
        *count += 1;
        names.push(name.to_owned());
    }
    names.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    Ok(names)
}

#[cfg(unix)]
fn unlink_at(parent: RawFd, name: &CStr, display_path: &Path, flags: i32) -> Result<(), String> {
    if unsafe { libc::unlinkat(parent, name.as_ptr(), flags) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::NotFound {
        return Ok(());
    }
    Err(format!(
        "cannot remove purge entry {}: {error}",
        display_path.display()
    ))
}

fn bounded_directory(root: &Path, limit: usize, label: &str) -> Result<Vec<fs::DirEntry>, String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)
        .map_err(|error| format!("cannot read {label} {}: {error}", root.display()))?
    {
        if entries.len() >= limit {
            return Err(format!("{label} exceeds the {limit}-entry limit"));
        }
        entries.push(entry.map_err(|error| format!("cannot enumerate {label}: {error}"))?);
    }
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

fn require_real_directory(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!("{label} must be a real directory"));
    }
    Ok(())
}

fn run_activity_epoch(run_dir: &Path) -> Result<u64, String> {
    let mut latest = metadata_epoch(run_dir)?;
    for name in ["journal.jsonl", "manifest.json"] {
        let path = run_dir.join(name);
        if !path_exists(&path)? {
            continue;
        }
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect run activity {}: {error}", path.display()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "run activity path {} must be a regular file",
                path.display()
            ));
        }
        latest = latest.max(system_time_epoch(
            metadata
                .modified()
                .map_err(|error| format!("cannot read run activity {}: {error}", path.display()))?,
            &path,
        )?);
    }
    Ok(latest)
}

fn metadata_epoch(path: &Path) -> Result<u64, String> {
    let modified = fs::symlink_metadata(path)
        .and_then(|metadata| metadata.modified())
        .map_err(|error| format!("cannot read run age for {}: {error}", path.display()))?;
    system_time_epoch(modified, path)
}

fn system_time_epoch(value: SystemTime, path: &Path) -> Result<u64, String> {
    value
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| format!("run timestamp predates the Unix epoch: {}", path.display()))
}

#[cfg(unix)]
fn run_writer_is_active(run_dir: &Path) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    let path = run_dir.join(RUN_WRITER_LEASE_PATH);
    if !path_exists(&path)? {
        return Ok(false);
    }
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(format!(
                "cannot open run writer lease {}: {error}",
                path.display()
            ));
        }
    };
    let metadata = file.metadata().map_err(|error| {
        format!(
            "cannot inspect run writer lease {}: {error}",
            path.display()
        )
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "run writer lease {} must be a regular file",
            path.display()
        ));
    }
    validate_private_metadata(&metadata, "run writer lease", false)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        let _ = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        return Ok(false);
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::WouldBlock {
        Ok(true)
    } else {
        Err(format!(
            "cannot inspect run writer lease {}: {error}",
            path.display()
        ))
    }
}

#[cfg(not(unix))]
fn run_writer_is_active(_run_dir: &Path) -> Result<bool, String> {
    Err("run writer lease inspection is unavailable on this platform".into())
}

fn now_epoch() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| "system clock predates the Unix epoch".to_string())
}

fn sync_directory(path: &Path) -> Result<(), String> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("cannot sync directory {}: {error}", path.display()))
}

fn anchor_path(root: &Path, run_id: &str) -> Result<PathBuf, String> {
    validate_run_id(run_id)?;
    Ok(root.join(format!("{run_id}.anchor.json")))
}

fn quarantine_record_path(root: &Path, run_id: &str) -> Result<PathBuf, String> {
    validate_run_id(run_id)?;
    Ok(root.join(format!("{run_id}.quarantine.json")))
}

fn recovery_record_path(root: &Path, run_id: &str) -> Result<PathBuf, String> {
    validate_run_id(run_id)?;
    Ok(root.join(format!("{run_id}.recovering.json")))
}

fn validate_run_id(run_id: &str) -> Result<(), String> {
    if !run_id.starts_with("run-")
        || run_id.len() > 160
        || !run_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err("run id has an unsafe format".into());
    }
    Ok(())
}

fn path_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
    }
}

fn object<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::dict(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

fn integer(value: u64) -> Result<Value, String> {
    i64::try_from(value)
        .map(Value::Int)
        .map_err(|_| "journal lifecycle integer exceeds i64".to_string())
}

fn optional_string(value: Option<&str>) -> Value {
    value.map_or(Value::None, Value::str)
}

fn encode(value: &Value) -> Result<String, String> {
    json::try_to_json(value).map_err(|error| format!("cannot encode lifecycle record: {error}"))
}

fn exact_fields(value: &Value, expected: &[&str], label: &str) -> Result<(), String> {
    let Value::Dict(fields) = value else {
        return Err(format!("{label} must be an object"));
    };
    let fields = fields.borrow();
    if fields.len() != expected.len() || expected.iter().any(|name| !fields.contains_key(name)) {
        return Err(format!("{label} has missing or unexpected fields"));
    }
    Ok(())
}

fn object_value(value: &Value, name: &str) -> Result<Value, String> {
    let Value::Dict(fields) = value else {
        return Err("journal lifecycle record must be an object".into());
    };
    fields
        .borrow()
        .get(name)
        .cloned()
        .ok_or_else(|| format!("journal lifecycle field {name:?} is missing"))
}

fn text_field(value: &Value, name: &str) -> Result<String, String> {
    let field = object_value(value, name)?;
    let Value::Str(text) = field else {
        return Err(format!("journal lifecycle field {name:?} must be text"));
    };
    Ok(text.as_str().to_string())
}

fn text(value: &Value, name: &str) -> Result<String, String> {
    text_field(value, name)
}

fn optional_text(value: &Value, name: &str) -> Result<Option<String>, String> {
    match object_value(value, name)? {
        Value::None => Ok(None),
        Value::Str(text) => Ok(Some(text.as_str().to_string())),
        _ => Err(format!(
            "journal lifecycle field {name:?} must be text or null"
        )),
    }
}

fn unsigned(value: &Value, name: &str) -> Result<u64, String> {
    match object_value(value, name)? {
        Value::Int(number) => u64::try_from(number)
            .map_err(|_| format!("journal lifecycle field {name:?} must be non-negative")),
        _ => Err(format!(
            "journal lifecycle field {name:?} must be an integer"
        )),
    }
}

fn validate_digest(value: &str, label: &str) -> Result<(), String> {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(format!("{label} must be 64 lowercase hexadecimal digits"))
    }
}

fn decode_hex(value: &str, bytes: usize, label: &str) -> Result<Vec<u8>, String> {
    if value.len() != bytes * 2 {
        return Err(format!("{label} has the wrong length"));
    }
    let input = value.as_bytes();
    let mut output = Vec::with_capacity(bytes);
    for index in 0..bytes {
        let high = hex_nibble(input[index * 2])
            .ok_or_else(|| format!("{label} is not lowercase hexadecimal"))?;
        let low = hex_nibble(input[index * 2 + 1])
            .ok_or_else(|| format!("{label} is not lowercase hexadecimal"))?;
        output.push((high << 4) | low);
    }
    Ok(output)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(all(test, unix, not(feature = "no-journal")))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, OpenOptionsExt, PermissionsExt};

    use crate::journal::{Journal, RunContext};
    use tempfile::TempDir;

    struct Fixture {
        project: TempDir,
        _external: TempDir,
        anchors: PathBuf,
        key: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let project = TempDir::new().unwrap();
            let external = TempDir::new().unwrap();
            let anchors = external.path().join("anchors");
            fs::create_dir(&anchors).unwrap();
            fs::set_permissions(&anchors, fs::Permissions::from_mode(0o700)).unwrap();
            let key = external.path().join("anchor.key");
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&key)
                .unwrap();
            file.write_all(b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n")
                .unwrap();
            file.sync_all().unwrap();
            Self {
                project,
                _external: external,
                anchors,
                key,
            }
        }

        fn sealed_run(&self) -> PathBuf {
            let mut journal =
                Journal::new(self.project.path(), "fixture", RunContext::default()).unwrap();
            journal.run_start("fixture", "test");
            journal.finish("ok").unwrap();
            let run_dir = journal.path.parent().unwrap().to_path_buf();
            drop(journal);
            run_dir
        }
    }

    fn lifecycle_options(
        now_epoch: u64,
        apply: bool,
        recovery_grace_seconds: u64,
    ) -> RunLifecycleOptions {
        RunLifecycleOptions {
            apply,
            now_epoch,
            orphan_grace_seconds: 1,
            recovery_grace_seconds,
        }
    }

    #[test]
    fn lifecycle_lock_releases_with_an_inherited_descriptor_still_open() {
        let state_root = TempDir::new().unwrap();
        let owner = lock_run_store(state_root.path()).unwrap();
        let inherited = owner.file.try_clone().unwrap();
        assert!(lock_run_store(state_root.path())
            .err()
            .unwrap()
            .contains("another run lifecycle operation"));
        drop(owner);
        let next = lock_run_store(state_root.path())
            .expect("scope exit releases the shared open-file-description lock");
        assert!(lock_run_store(state_root.path())
            .err()
            .unwrap()
            .contains("another run lifecycle operation"));
        drop(next);
        let _released = lock_run_store(state_root.path()).unwrap();
        drop(inherited);
    }

    #[test]
    fn anchor_is_create_only_and_detects_authenticated_payload_tampering() {
        let fixture = Fixture::new();
        let run_dir = fixture.sealed_run();
        fs::set_permissions(&fixture.key, fs::Permissions::from_mode(0o644)).unwrap();
        let error = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap_err();
        assert!(error.contains("group or other permissions"), "{error}");
        fs::set_permissions(&fixture.key, fs::Permissions::from_mode(0o600)).unwrap();
        let first = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap();
        assert!(first.created);
        let second = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap();
        assert!(!second.created);
        assert_eq!(first.anchor_sha256, second.anchor_sha256);
        assert_eq!(first.retention_until_epoch, second.retention_until_epoch);

        let mut bytes = fs::read(&first.anchor_path).unwrap();
        let offset = bytes
            .windows(b"fixture".len())
            .position(|window| window == b"fixture")
            .unwrap();
        bytes[offset] = b'F';
        fs::set_permissions(&first.anchor_path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&first.anchor_path, bytes).unwrap();
        let error = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap_err();
        assert!(error.contains("authentication failed"), "{error}");
    }

    #[test]
    fn retention_quarantines_recovers_and_purges_only_after_grace() {
        let fixture = Fixture::new();
        let run_dir = fixture.sealed_run();
        let anchor = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap();
        let run_id = anchor.run_id.clone();
        let expires = anchor.retention_until_epoch;

        let preview = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires, false, 10),
        )
        .unwrap();
        assert_eq!(preview.quarantine_planned, 1);
        assert_eq!(preview.quarantined, 0);
        assert!(run_dir.exists());

        let applied = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires, true, 10),
        )
        .unwrap();
        assert_eq!(applied.quarantined, 1);
        assert!(!run_dir.exists());
        let quarantine = fixture.project.path().join(".sema/run-quarantine");
        let record = quarantine_record_path(&quarantine, &run_id).unwrap();
        let recovering = recovery_record_path(&quarantine, &run_id).unwrap();
        fs::rename(&record, &recovering).unwrap();

        let recovered =
            recover_quarantined_run(fixture.project.path(), &fixture.key, &run_id).unwrap();
        assert_eq!(recovered, run_dir);
        assert!(run_dir.exists());
        assert!(!recovering.exists());

        let requarantined = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires + 1, true, 10),
        )
        .unwrap();
        assert_eq!(requarantined.quarantined, 1);
        let purged = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires + 11, true, 10),
        )
        .unwrap();
        assert_eq!(purged.purged, 1);
        assert!(!run_dir.exists());
        assert!(!quarantine.join(&run_id).exists());
        assert!(!quarantine_record_path(&quarantine, &run_id)
            .unwrap()
            .exists());
    }

    #[test]
    fn unauthenticated_quarantine_mutation_cannot_trigger_purge() {
        let fixture = Fixture::new();
        let run_dir = fixture.sealed_run();
        let anchor = anchor_journal_run(&run_dir, &fixture.anchors, &fixture.key).unwrap();
        let expires = anchor.retention_until_epoch;
        maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires, true, 10),
        )
        .unwrap();
        let quarantine = fixture.project.path().join(".sema/run-quarantine");
        let record = quarantine_record_path(&quarantine, &anchor.run_id).unwrap();
        let mut bytes = fs::read(&record).unwrap();
        let offset = bytes
            .windows(b"retention-expired".len())
            .position(|window| window == b"retention-expired")
            .unwrap();
        bytes[offset] = b'R';
        fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&record, bytes).unwrap();

        let error = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(expires + 10, true, 10),
        )
        .unwrap_err();
        assert!(error.contains("authentication failed"), "{error}");
        assert!(quarantine.join(&anchor.run_id).exists());
    }

    #[test]
    fn bounded_purge_unlinks_symlinks_without_following_them() {
        let fixture = TempDir::new().unwrap();
        let outside = fixture.path().join("outside");
        let purge = fixture.path().join("purge");
        fs::create_dir(&outside).unwrap();
        fs::create_dir(&purge).unwrap();
        fs::write(outside.join("protected"), b"retain").unwrap();
        fs::write(purge.join("local"), b"delete").unwrap();
        symlink(&outside, purge.join("external")).unwrap();

        remove_tree_bounded(&purge).unwrap();

        assert!(!purge.exists());
        assert_eq!(fs::read(outside.join("protected")).unwrap(), b"retain");
    }

    #[test]
    fn bounded_purge_rejects_same_device_directory_replacement() {
        let fixture = TempDir::new().unwrap();
        let purge = fixture.path().join("purge");
        let child = purge.join("child");
        fs::create_dir(&purge).unwrap();
        fs::create_dir(&child).unwrap();
        fs::write(child.join("original"), b"retain").unwrap();

        let parent = open_directory(fixture.path(), "test purge parent").unwrap();
        let name = CString::new("purge").unwrap();
        let root = open_directory_at(parent.as_raw_fd(), &name, &purge, "test purge root")
            .unwrap()
            .unwrap();
        let identity = directory_identity(&root, &purge).unwrap();
        let mut count = 0;
        let snapshot =
            snapshot_purge_directory(&root, &purge, identity.device, 0, &mut count).unwrap();
        drop(root);

        let moved = purge.join("moved");
        fs::rename(&child, &moved).unwrap();
        fs::create_dir(&child).unwrap();
        fs::write(child.join("replacement"), b"retain").unwrap();
        let error = delete_purge_directory(parent.as_raw_fd(), &name, &purge, identity, &snapshot)
            .unwrap_err();

        assert!(error.contains("refuses replaced directory"), "{error}");
        assert_eq!(fs::read(moved.join("original")).unwrap(), b"retain");
        assert_eq!(fs::read(child.join("replacement")).unwrap(), b"retain");
    }

    #[test]
    fn active_writer_lease_prevents_orphan_reclamation() {
        let fixture = Fixture::new();
        let mut journal =
            Journal::new(fixture.project.path(), "fixture", RunContext::default()).unwrap();
        journal.run_start("fixture", "test");
        let run_dir = journal.path.parent().unwrap().to_path_buf();
        assert!(run_dir.join(RUN_WRITER_LEASE_PATH).exists());

        let report = maintain_journal_runs(
            fixture.project.path(),
            &fixture.anchors,
            &fixture.key,
            lifecycle_options(i64::MAX as u64, true, 10),
        )
        .unwrap();
        assert_eq!(report.retained, 1);
        assert_eq!(report.quarantine_planned, 0);
        assert!(run_dir.exists());

        journal.finish("ok").unwrap();
        assert!(!run_dir.join(RUN_WRITER_LEASE_PATH).exists());
    }
}
