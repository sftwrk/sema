//! Durable, fail-closed patch overlay (§5.11).
//!
//! Persistent patches live under `<project>/.sema/patches/`. `ledger.jsonl` is
//! canonical, versioned JSON with contiguous sequence numbers and a SHA-256
//! chain; every patch record pins the exact source byte count and digest. Replay
//! validates the complete ledger and every referenced source before installing
//! anything. Corrupt, legacy, escaped, linked, or incomplete state aborts load.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sema_core::ast::{DeclKind, StmtKind};
use sha2::{Digest, Sha256};

use crate::dict::DictVal;
use crate::interp::{type_last_name, Interp};
use crate::journal::{iso8601, now_epoch};
use crate::json::{self, JsonLimits};
use crate::value::Value;

const LEDGER_FORMAT: &str = "sema.patch-ledger/v1";
const LEDGER_CHAIN_DOMAIN: &[u8] = b"sema.patch-ledger-chain/v1\0";
const MAX_LEDGER_BYTES: u64 = 4 * 1024 * 1024;
const MAX_LEDGER_LINE_BYTES: usize = 32 * 1024;
const MAX_LEDGER_RECORDS: usize = 1_024;
const MAX_PATCH_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_PATCH_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FUNCTIONS_PER_PATCH: usize = 256;
const MAX_REASON_BYTES: usize = 4 * 1024;
const MAX_IDENTIFIER_BYTES: usize = 128;

const LEDGER_JSON_LIMITS: JsonLimits = JsonLimits {
    bytes: MAX_LEDGER_LINE_BYTES,
    depth: 8,
    members: 512,
    string_bytes: MAX_REASON_BYTES,
};

#[derive(Clone, Debug)]
struct PatchRecord {
    id: String,
    module: String,
    functions: Vec<String>,
    source_sha256: String,
    source_bytes: u64,
}

#[derive(Debug)]
struct LedgerState {
    exists: bool,
    bytes: u64,
    next_seq: u64,
    previous: [u8; 32],
    patches: Vec<PatchRecord>,
    active: Vec<PatchRecord>,
}

struct VerifiedLedger {
    state: LedgerState,
    active_sources: BTreeMap<String, String>,
}

impl LedgerState {
    fn empty() -> LedgerState {
        LedgerState {
            exists: false,
            bytes: 0,
            next_seq: 1,
            previous: chain_seed(),
            patches: Vec::new(),
            active: Vec::new(),
        }
    }
}

impl Interp {
    fn existing_patches_dir(&self) -> Result<Option<PathBuf>, String> {
        let root = canonical_real_directory(&self.root, "project root")?;
        let sema = self.root.join(".sema");
        if !entry_exists(&sema)? {
            return Ok(None);
        }
        let sema = canonical_child_directory(&sema, &root, "Sema state directory")?;
        let patches = sema.join("patches");
        if !entry_exists(&patches)? {
            return Ok(None);
        }
        canonical_child_directory(&patches, &root, "patch store").map(Some)
    }

    fn ensure_patches_dir(&self) -> Result<PathBuf, String> {
        let root = canonical_real_directory(&self.root, "project root")?;
        let sema_path = self.root.join(".sema");
        create_private_directory(&sema_path, "Sema state directory")?;
        let sema = canonical_child_directory(&sema_path, &root, "Sema state directory")?;
        let patches_path = sema.join("patches");
        create_private_directory(&patches_path, "patch store")?;
        canonical_child_directory(&patches_path, &root, "patch store")
    }

    /// Persist an accepted live patch and return its durable id. The source is
    /// created before the index record; a crash at either boundary leaves loud,
    /// unverifiable state instead of a silently partial replay.
    pub(crate) fn persist_patch(
        &mut self,
        module: &str,
        functions: &[String],
        source: &str,
        reason: &str,
    ) -> Result<String, String> {
        let run_id = self.journal.run_id()?.to_string();
        validate_module_identifier(module)?;
        if !self.module_envs.contains_key(module) {
            return Err(format!("no live module '{module}'"));
        }
        validate_functions(functions)?;
        validate_bounded_text(reason, MAX_REASON_BYTES, "patch reason")?;
        let source_bytes = u64::try_from(source.len())
            .map_err(|_| "patch source byte count does not fit u64".to_string())?;
        if source_bytes == 0 || source_bytes > MAX_PATCH_BYTES {
            return Err(format!(
                "patch source must be 1..={MAX_PATCH_BYTES} bytes, got {source_bytes}"
            ));
        }
        let declared = patch_definition_names(source)?;
        if declared != functions {
            return Err(format!(
                "patch metadata functions do not match source: recorded {:?}, declared {:?}",
                functions, declared
            ));
        }

        let dir = self.ensure_patches_dir()?;
        let verified = load_verified_ledger(Some(&dir))?;
        let state = verified.state;
        if state.patches.len() == MAX_LEDGER_RECORDS {
            return Err(format!(
                "patch ledger reached the {MAX_LEDGER_RECORDS}-record limit"
            ));
        }
        let aggregate = state
            .patches
            .iter()
            .try_fold(source_bytes, |total, patch| {
                total.checked_add(patch.source_bytes)
            })
            .ok_or_else(|| "aggregate patch source byte count overflow".to_string())?;
        if aggregate > MAX_TOTAL_PATCH_BYTES {
            return Err(format!(
                "patch sources exceed the {MAX_TOTAL_PATCH_BYTES}-byte aggregate limit"
            ));
        }

        let digest = sha256_hex(source.as_bytes());
        let id = patch_id(state.next_seq, &digest);
        validate_patch_identifier(&id)?;
        let source_path = dir.join(format!("{id}.sema"));
        create_patch_source(&source_path, &dir, source.as_bytes())?;

        validate_run_identifier(&run_id)?;
        let record = patch_record_value(
            state.next_seq,
            &state.previous,
            &id,
            module,
            functions,
            reason,
            &run_id,
            &digest,
            source_bytes,
        );
        if let Err(error) = append_record(&dir, &state, record) {
            let _ = fs::remove_file(&source_path);
            return Err(error);
        }

        let replay = load_verified_ledger(Some(&dir))?;
        if replay.state.next_seq != state.next_seq + 1
            || replay.state.active.last().map(|patch| patch.id.as_str()) != Some(id.as_str())
        {
            return Err("patch ledger readback did not contain the appended patch".into());
        }
        self.journal.modification(
            "patch.persisted",
            &[
                ("id", id.clone()),
                ("module", module.to_string()),
                ("functions", functions.join(",")),
                ("reason", reason.to_string()),
                ("source_sha256", digest),
            ],
        );
        Ok(id)
    }

    /// Validate the entire persistent overlay, then install active patches in
    /// ledger order. Any error aborts project load; there is no skip path.
    pub(crate) fn replay_patches(&mut self) -> Result<(), String> {
        if !self.persist_enabled() {
            return Ok(());
        }
        let dir = self.existing_patches_dir()?;
        let verified = load_verified_ledger(dir.as_deref())?;
        if verified.state.active.is_empty() {
            return Ok(());
        }

        let mut ready = Vec::with_capacity(verified.state.active.len());
        for patch in &verified.state.active {
            if !self.module_envs.contains_key(&patch.module) {
                return Err(format!(
                    "patch ledger references unknown module '{}'",
                    patch.module
                ));
            }
            let source = verified
                .active_sources
                .get(&patch.id)
                .ok_or_else(|| format!("verified patch source '{}' is unavailable", patch.id))?;
            let names = patch_definition_names(source)?;
            if names != patch.functions {
                return Err(format!(
                    "patch '{}' function metadata mismatch: recorded {:?}, source {:?}",
                    patch.id, patch.functions, names
                ));
            }
            ready.push((patch.clone(), source.clone()));
        }

        for (patch, source) in ready {
            let names = self.install_patch_source(&patch.module, &source)?;
            if names != patch.functions {
                return Err(format!(
                    "patch '{}' installed unexpected functions: {:?}",
                    patch.id, names
                ));
            }
            self.journal.decision(
                "patch.replay",
                &[
                    ("id", patch.id),
                    ("module", patch.module),
                    ("functions", names.join(",")),
                    ("status", "verified".to_string()),
                ],
            );
        }
        self.journal.record(
            "patch.overlay",
            &[("active", verified.state.active.len().to_string())],
        );
        Ok(())
    }

    /// Append a verified revert marker. Errors are surfaced by `code.revert()`.
    pub(crate) fn revert_patches(&mut self) -> Result<i64, String> {
        let run_id = self.journal.run_id()?.to_string();
        let Some(dir) = self.existing_patches_dir()? else {
            return Ok(0);
        };
        let verified = load_verified_ledger(Some(&dir))?;
        let count = verified.state.active.len();
        if count == 0 {
            return Ok(0);
        }
        validate_run_identifier(&run_id)?;
        let record = revert_record_value(
            verified.state.next_seq,
            &verified.state.previous,
            count,
            &run_id,
        );
        append_record(&dir, &verified.state, record)?;
        let readback = load_verified_ledger(Some(&dir))?;
        if !readback.state.active.is_empty() {
            return Err("patch ledger readback did not apply the revert marker".into());
        }
        self.journal
            .modification("patch.revert", &[("reverted", count.to_string())]);
        i64::try_from(count).map_err(|_| "reverted patch count does not fit i64".to_string())
    }

    /// Return the verified active overlay in ledger order — `(patch id,
    /// target module, exact source text)` — only after revalidating the
    /// durable ledger and every referenced source byte. This is the effective
    /// post-replay lineage the immutable source snapshot records.
    pub(crate) fn active_patches(&self) -> Result<Vec<ActivePatch>, String> {
        let dir = self.existing_patches_dir()?;
        let verified = load_verified_ledger(dir.as_deref())?;
        verified
            .state
            .active
            .into_iter()
            .map(|patch| {
                let source = verified
                    .active_sources
                    .get(&patch.id)
                    .cloned()
                    .ok_or_else(|| format!("verified patch source '{}' is missing", patch.id))?;
                Ok(ActivePatch {
                    id: patch.id,
                    module: patch.module,
                    source,
                })
            })
            .collect()
    }
}

/// One verified, currently-active persistent patch: the effective overlay unit.
pub(crate) struct ActivePatch {
    pub(crate) id: String,
    pub(crate) module: String,
    pub(crate) source: String,
}

fn load_verified_ledger(dir: Option<&Path>) -> Result<VerifiedLedger, String> {
    let Some(dir) = dir else {
        return Ok(VerifiedLedger {
            state: LedgerState::empty(),
            active_sources: BTreeMap::new(),
        });
    };
    let ledger_path = dir.join("ledger.jsonl");
    let state = match fs::symlink_metadata(&ledger_path) {
        Ok(_) => {
            let bytes = read_stable_regular_file(
                &ledger_path,
                dir,
                None,
                MAX_LEDGER_BYTES,
                "patch ledger",
            )?;
            parse_ledger(&bytes)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => LedgerState::empty(),
        Err(error) => {
            return Err(format!(
                "cannot inspect patch ledger {}: {error}",
                ledger_path.display()
            ))
        }
    };

    validate_patch_directory(dir, &state)?;
    let mut source_by_id = BTreeMap::new();
    for patch in &state.patches {
        let path = dir.join(format!("{}.sema", patch.id));
        let bytes = read_stable_regular_file(
            &path,
            dir,
            Some(patch.source_bytes),
            MAX_PATCH_BYTES,
            "patch source",
        )?;
        let digest = sha256_hex(&bytes);
        if digest != patch.source_sha256 {
            return Err(format!(
                "patch source SHA-256 mismatch for '{}': expected {}, got {}",
                patch.id, patch.source_sha256, digest
            ));
        }
        let source = String::from_utf8(bytes)
            .map_err(|_| format!("patch source '{}' is not valid UTF-8", patch.id))?;
        source_by_id.insert(patch.id.clone(), source);
    }
    let active_sources = state
        .active
        .iter()
        .map(|patch| {
            source_by_id
                .get(&patch.id)
                .cloned()
                .map(|source| (patch.id.clone(), source))
                .ok_or_else(|| format!("patch source '{}' is missing", patch.id))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    Ok(VerifiedLedger {
        state,
        active_sources,
    })
}

fn parse_ledger(bytes: &[u8]) -> Result<LedgerState, String> {
    if bytes.is_empty() {
        return Err("patch ledger exists but is empty or truncated".into());
    }
    if bytes.last() != Some(&b'\n') {
        return Err("patch ledger is truncated: final record has no newline".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "patch ledger is not valid UTF-8")?;
    let lines = text.split_terminator('\n').collect::<Vec<_>>();
    if lines.len() > MAX_LEDGER_RECORDS {
        return Err(format!(
            "patch ledger exceeds the {MAX_LEDGER_RECORDS}-record limit"
        ));
    }
    let mut previous = chain_seed();
    let mut patches = Vec::new();
    let mut active = Vec::new();
    let mut total_patch_bytes = 0_u64;

    for (index, line) in lines.iter().enumerate() {
        let seq = u64::try_from(index + 1).map_err(|_| "patch sequence overflow")?;
        if line.is_empty() {
            return Err(format!("patch ledger record {seq} is blank"));
        }
        if line.len() > MAX_LEDGER_LINE_BYTES {
            return Err(format!(
                "patch ledger record {seq} exceeds the {MAX_LEDGER_LINE_BYTES}-byte line limit"
            ));
        }
        let decoded = decode_record(line, seq, &previous)?;
        previous = decoded.hash;
        match decoded.kind {
            DecodedKind::Patch(patch) => {
                if patches
                    .iter()
                    .any(|prior: &PatchRecord| prior.id == patch.id)
                {
                    return Err(format!("duplicate patch id '{}'", patch.id));
                }
                total_patch_bytes = total_patch_bytes
                    .checked_add(patch.source_bytes)
                    .ok_or_else(|| "aggregate patch source byte count overflow".to_string())?;
                if total_patch_bytes > MAX_TOTAL_PATCH_BYTES {
                    return Err(format!(
                        "patch ledger exceeds the {MAX_TOTAL_PATCH_BYTES}-byte aggregate source limit"
                    ));
                }
                active.push(patch.clone());
                patches.push(patch);
            }
            DecodedKind::Revert(reverted) => {
                if reverted == 0 || reverted != active.len() {
                    return Err(format!(
                        "patch ledger revert at sequence {seq} declares {reverted} patches but {} are active",
                        active.len()
                    ));
                }
                active.clear();
            }
        }
    }

    Ok(LedgerState {
        exists: true,
        bytes: u64::try_from(bytes.len()).map_err(|_| "patch ledger size overflow")?,
        next_seq: u64::try_from(lines.len())
            .map_err(|_| "patch sequence overflow")?
            .checked_add(1)
            .ok_or_else(|| "patch sequence overflow".to_string())?,
        previous,
        patches,
        active,
    })
}

struct DecodedRecord {
    hash: [u8; 32],
    kind: DecodedKind,
}

enum DecodedKind {
    Patch(PatchRecord),
    Revert(usize),
}

fn decode_record(
    line: &str,
    expected_seq: u64,
    expected_previous: &[u8; 32],
) -> Result<DecodedRecord, String> {
    let value = json::parse_with_limits(line, LEDGER_JSON_LIMITS).map_err(|error| {
        format!("invalid patch ledger JSON at sequence {expected_seq}: {error}")
    })?;
    let Value::Dict(fields) = value else {
        return Err(format!(
            "patch ledger record {expected_seq} must be a JSON object"
        ));
    };
    let mut fields = fields.borrow().clone();
    let hash_text = required_string(&mut fields, "hash", expected_seq)?;
    let hash = decode_hash(&hash_text, "hash", expected_seq)?;
    let unsigned = Value::Dict(Rc::new(RefCell::new(fields.clone())));
    require_string_value(&mut fields, "format", LEDGER_FORMAT, expected_seq)?;
    let sequence = required_u64(&mut fields, "seq", expected_seq)?;
    if sequence != expected_seq {
        return Err(format!(
            "patch ledger sequence gap: expected {expected_seq}, got {sequence}"
        ));
    }
    let previous_text = required_string(&mut fields, "prev", expected_seq)?;
    let previous = decode_hash(&previous_text, "prev", expected_seq)?;
    if previous != *expected_previous {
        return Err(format!(
            "patch ledger previous-hash mismatch at sequence {expected_seq}"
        ));
    }
    let time = required_string(&mut fields, "time", expected_seq)?;
    validate_timestamp(&time)?;
    let kind = required_string(&mut fields, "kind", expected_seq)?;

    let kind = match kind.as_str() {
        "patch" => {
            let id = required_string(&mut fields, "id", expected_seq)?;
            validate_patch_identifier(&id)?;
            let module = required_string(&mut fields, "module", expected_seq)?;
            validate_module_identifier(&module)?;
            let functions = required_string_list(&mut fields, "functions", expected_seq)?;
            validate_functions(&functions)?;
            let reason = required_string(&mut fields, "reason", expected_seq)?;
            validate_bounded_text(&reason, MAX_REASON_BYTES, "patch reason")?;
            let source_sha256 = required_string(&mut fields, "source_sha256", expected_seq)?;
            decode_hash(&source_sha256, "source_sha256", expected_seq)?;
            let source_bytes = required_u64(&mut fields, "source_bytes", expected_seq)?;
            if source_bytes == 0 || source_bytes > MAX_PATCH_BYTES {
                return Err(format!(
                    "patch source byte count at sequence {expected_seq} must be 1..={MAX_PATCH_BYTES}"
                ));
            }
            let expected_id = patch_id(expected_seq, &source_sha256);
            if id != expected_id {
                return Err(format!(
                    "patch id mismatch at sequence {expected_seq}: expected '{expected_id}', got '{id}'"
                ));
            }
            DecodedKind::Patch(PatchRecord {
                id,
                module,
                functions,
                source_sha256,
                source_bytes,
            })
        }
        "revert" => {
            let reverted = required_u64(&mut fields, "reverted", expected_seq)?;
            DecodedKind::Revert(
                usize::try_from(reverted)
                    .map_err(|_| format!("revert count at sequence {expected_seq} is too large"))?,
            )
        }
        other => {
            return Err(format!(
                "unknown patch ledger record kind '{other}' at sequence {expected_seq}"
            ))
        }
    };
    let run_id = required_string(&mut fields, "run_id", expected_seq)?;
    validate_run_identifier(&run_id)?;
    if !fields.is_empty() {
        let unknown = fields
            .string_entries()
            .map_err(|_| format!("patch ledger record {expected_seq} contains a non-string key"))?
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "unknown patch ledger fields at sequence {expected_seq}: {}",
            unknown
        ));
    }
    let unsigned_json = json::try_to_json(&unsigned)
        .map_err(|error| format!("cannot canonicalize patch ledger record: {error}"))?;
    let authenticated = chain_hash(expected_previous, &unsigned_json);
    if hash != authenticated {
        return Err(format!(
            "patch ledger SHA-256 mismatch at sequence {expected_seq}"
        ));
    }
    Ok(DecodedRecord { hash, kind })
}

fn patch_record_value(
    seq: u64,
    previous: &[u8; 32],
    id: &str,
    module: &str,
    functions: &[String],
    reason: &str,
    run_id: &str,
    source_sha256: &str,
    source_bytes: u64,
) -> Value {
    let mut fields = common_record_fields(seq, previous, "patch", run_id);
    fields.insert(
        "functions".into(),
        Value::list(functions.iter().cloned().map(Value::str).collect()),
    );
    fields.insert("id".into(), Value::str(id));
    fields.insert("module".into(), Value::str(module));
    fields.insert("reason".into(), Value::str(reason));
    fields.insert("source_bytes".into(), Value::Int(source_bytes as i64));
    fields.insert("source_sha256".into(), Value::str(source_sha256));
    Value::dict(fields)
}

fn revert_record_value(seq: u64, previous: &[u8; 32], reverted: usize, run_id: &str) -> Value {
    let mut fields = common_record_fields(seq, previous, "revert", run_id);
    fields.insert("reverted".into(), Value::Int(reverted as i64));
    Value::dict(fields)
}

fn common_record_fields(
    seq: u64,
    previous: &[u8; 32],
    kind: &str,
    run_id: &str,
) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();
    fields.insert("format".into(), Value::str(LEDGER_FORMAT));
    fields.insert("kind".into(), Value::str(kind));
    fields.insert("prev".into(), Value::str(hash_hex(previous)));
    fields.insert("run_id".into(), Value::str(run_id));
    fields.insert("seq".into(), Value::Int(seq as i64));
    fields.insert("time".into(), Value::str(iso8601(now_epoch())));
    fields
}

fn append_record(dir: &Path, state: &LedgerState, record: Value) -> Result<(), String> {
    let Value::Dict(fields) = record else {
        unreachable!("ledger records are objects")
    };
    let mut fields = fields.borrow().clone();
    let unsigned = Value::Dict(Rc::new(RefCell::new(fields.clone())));
    let unsigned_json = json::try_to_json(&unsigned)
        .map_err(|error| format!("cannot encode patch ledger record: {error}"))?;
    let hash = chain_hash(&state.previous, &unsigned_json);
    fields
        .try_insert_string("hash".into(), Value::str(hash_hex(&hash)))
        .map_err(|error| format!("cannot add patch ledger hash: {error}"))?;
    let mut line = json::try_to_json(&Value::Dict(Rc::new(RefCell::new(fields))))
        .map_err(|error| format!("cannot encode authenticated patch ledger record: {error}"))?;
    line.push('\n');
    if line.len() > MAX_LEDGER_LINE_BYTES {
        return Err(format!(
            "patch ledger record exceeds the {MAX_LEDGER_LINE_BYTES}-byte line limit"
        ));
    }
    let next_bytes = state
        .bytes
        .checked_add(u64::try_from(line.len()).map_err(|_| "patch record size overflow")?)
        .ok_or_else(|| "patch ledger size overflow".to_string())?;
    if next_bytes > MAX_LEDGER_BYTES {
        return Err(format!(
            "patch ledger exceeds the {MAX_LEDGER_BYTES}-byte limit"
        ));
    }

    let path = dir.join("ledger.jsonl");
    let mut options = OpenOptions::new();
    options.read(true).append(true);
    if state.exists {
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect patch ledger {}: {error}", path.display()))?;
        verify_named_regular(&path, dir, &metadata, true, "patch ledger")?;
    } else {
        options.create_new(true);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| format!("cannot open patch ledger {}: {error}", path.display()))?;
    verify_open_binding(&file, &path, dir, Some(state.bytes), true, "patch ledger")?;
    secure_open_file(&file, &path)?;
    verify_open_binding(&file, &path, dir, Some(state.bytes), true, "patch ledger")?;
    file.write_all(line.as_bytes())
        .map_err(|error| format!("cannot append patch ledger {}: {error}", path.display()))?;
    file.flush()
        .map_err(|error| format!("cannot flush patch ledger {}: {error}", path.display()))?;
    file.sync_all()
        .map_err(|error| format!("cannot sync patch ledger {}: {error}", path.display()))?;
    verify_open_binding(&file, &path, dir, Some(next_bytes), true, "patch ledger")
}

fn create_patch_source(path: &Path, dir: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("cannot create patch source {}: {error}", path.display()))?;
    verify_open_binding(&file, path, dir, Some(0), true, "patch source")?;
    secure_open_file(&file, path)?;
    verify_open_binding(&file, path, dir, Some(0), true, "patch source")?;
    file.write_all(bytes)
        .map_err(|error| format!("cannot write patch source {}: {error}", path.display()))?;
    file.flush()
        .map_err(|error| format!("cannot flush patch source {}: {error}", path.display()))?;
    file.sync_all()
        .map_err(|error| format!("cannot sync patch source {}: {error}", path.display()))?;
    verify_open_binding(
        &file,
        path,
        dir,
        Some(bytes.len() as u64),
        true,
        "patch source",
    )?;
    let readback = read_stable_regular_file(
        path,
        dir,
        Some(bytes.len() as u64),
        MAX_PATCH_BYTES,
        "patch source",
    )?;
    if readback != bytes {
        return Err(format!(
            "patch source readback differs from written bytes: {}",
            path.display()
        ));
    }
    Ok(())
}

fn read_stable_regular_file(
    path: &Path,
    boundary: &Path,
    expected_bytes: Option<u64>,
    max_bytes: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    let named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    verify_named_regular(path, boundary, &named, true, label)?;
    let mut file = File::open(path)
        .map_err(|error| format!("cannot open {label} {}: {error}", path.display()))?;
    verify_open_binding(&file, path, boundary, expected_bytes, true, label)?;
    let bytes = file
        .metadata()
        .map_err(|error| format!("cannot inspect open {label} {}: {error}", path.display()))?
        .len();
    if bytes > max_bytes {
        return Err(format!(
            "{label} exceeds the {max_bytes}-byte limit: {} ({bytes} bytes)",
            path.display()
        ));
    }
    let capacity = usize::try_from(bytes).map_err(|_| format!("{label} is too large to read"))?;
    let mut first = Vec::with_capacity(capacity);
    Read::by_ref(&mut file)
        .take(max_bytes + 1)
        .read_to_end(&mut first)
        .map_err(|error| format!("cannot read {label} {}: {error}", path.display()))?;
    if first.len() as u64 != bytes {
        return Err(format!(
            "{label} changed while being read: {}",
            path.display()
        ));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("cannot rewind {label} {}: {error}", path.display()))?;
    let mut second = Vec::with_capacity(first.len());
    Read::by_ref(&mut file)
        .take(max_bytes + 1)
        .read_to_end(&mut second)
        .map_err(|error| format!("cannot reread {label} {}: {error}", path.display()))?;
    if first != second {
        return Err(format!(
            "{label} changed while being read: {}",
            path.display()
        ));
    }
    verify_open_binding(&file, path, boundary, Some(bytes), true, label)?;
    Ok(first)
}

fn validate_patch_directory(dir: &Path, state: &LedgerState) -> Result<(), String> {
    let mut expected = state
        .patches
        .iter()
        .map(|patch| format!("{}.sema", patch.id))
        .collect::<BTreeSet<_>>();
    if state.exists {
        expected.insert("ledger.jsonl".into());
    }
    let mut actual = BTreeSet::new();
    for entry in fs::read_dir(dir)
        .map_err(|error| format!("cannot read patch store {}: {error}", dir.display()))?
    {
        let entry = entry.map_err(|error| format!("cannot read patch store entry: {error}"))?;
        if actual.len() > MAX_LEDGER_RECORDS + 1 {
            return Err("patch store contains too many entries".into());
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "patch store contains a non-UTF-8 filename".to_string())?;
        let metadata = fs::symlink_metadata(entry.path())
            .map_err(|error| format!("cannot inspect patch store entry '{}': {error}", name))?;
        verify_named_regular(&entry.path(), dir, &metadata, true, "patch store entry")?;
        actual.insert(name);
    }
    if actual != expected {
        let missing = expected.difference(&actual).cloned().collect::<Vec<_>>();
        let unknown = actual.difference(&expected).cloned().collect::<Vec<_>>();
        return Err(format!(
            "patch store does not match its ledger: missing [{}], unknown [{}]",
            missing.join(", "),
            unknown.join(", ")
        ));
    }
    Ok(())
}

pub(crate) fn patch_definition_names(source: &str) -> Result<Vec<String>, String> {
    let parsed = sema_core::parser::parse(source)
        .map_err(|error| format!("patch parse error: {}", error.message))?;
    let mut names = Vec::new();
    for declaration in parsed.decls {
        match declaration.kind {
            DeclKind::Def(definition) => names.push(patch_function_name(*definition)?),
            DeclKind::Struct(structure) => {
                if !structure.fields.is_empty()
                    || !structure.traits.is_empty()
                    || !structure.type_params.is_empty()
                {
                    return Err(format!(
                        "patch struct '{}' contains schema or conformance changes the live overlay cannot install",
                        structure.name
                    ));
                }
                names.extend(method_names(&structure.name, structure.items)?);
            }
            DeclKind::Enum(enumeration) => {
                if !enumeration.variants.is_empty()
                    || !enumeration.traits.is_empty()
                    || !enumeration.type_params.is_empty()
                {
                    return Err(format!(
                        "patch enum '{}' contains variants or conformance changes the live overlay cannot install",
                        enumeration.name
                    ));
                }
                names.extend(method_names(&enumeration.name, enumeration.items)?);
            }
            DeclKind::Impl(implementation) => {
                names.extend(method_names(
                    &type_last_name(&implementation.for_type),
                    implementation.items,
                )?);
            }
            _ => {
                return Err(
                    "patch source contains a declaration the live overlay cannot install".into(),
                )
            }
        }
    }
    if names.is_empty() {
        return Err("patch source declares no installable function or method".into());
    }
    validate_functions(&names)?;
    Ok(names)
}

fn method_names(owner: &str, items: Vec<sema_core::ast::Stmt>) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for item in items {
        match item.kind {
            StmtKind::Def(definition) => {
                names.push(format!("{owner}.{}", patch_function_name(*definition)?));
            }
            _ => {
                return Err(format!(
                    "patch declaration for '{owner}' contains a non-method item"
                ))
            }
        }
    }
    Ok(names)
}

fn patch_function_name(definition: sema_core::ast::FnDef) -> Result<String, String> {
    if !definition.decorators.is_empty() {
        return Err(format!(
            "patch function '{}' uses decorators the live overlay cannot install faithfully",
            definition.name
        ));
    }
    Ok(definition.name)
}

fn required_string(fields: &mut DictVal, name: &str, seq: u64) -> Result<String, String> {
    match fields.remove(name) {
        Some(Value::Str(value)) => Ok(value.as_str().to_string()),
        Some(_) => Err(format!(
            "patch ledger field '{name}' at sequence {seq} must be a string"
        )),
        None => Err(format!(
            "patch ledger record {seq} is missing field '{name}'"
        )),
    }
}

fn require_string_value(
    fields: &mut DictVal,
    name: &str,
    expected: &str,
    seq: u64,
) -> Result<(), String> {
    let value = required_string(fields, name, seq)?;
    if value == expected {
        Ok(())
    } else {
        Err(format!(
            "unsupported patch ledger {name} '{value}' at sequence {seq}; expected '{expected}'"
        ))
    }
}

fn required_u64(fields: &mut DictVal, name: &str, seq: u64) -> Result<u64, String> {
    match fields.remove(name) {
        Some(Value::Int(value)) => u64::try_from(value).map_err(|_| {
            format!("patch ledger field '{name}' at sequence {seq} must be non-negative")
        }),
        Some(_) => Err(format!(
            "patch ledger field '{name}' at sequence {seq} must be an integer"
        )),
        None => Err(format!(
            "patch ledger record {seq} is missing field '{name}'"
        )),
    }
}

fn required_string_list(fields: &mut DictVal, name: &str, seq: u64) -> Result<Vec<String>, String> {
    let Some(Value::List(items)) = fields.remove(name) else {
        return Err(format!(
            "patch ledger field '{name}' at sequence {seq} must be an array"
        ));
    };
    let parsed = items
        .borrow()
        .iter()
        .map(|item| match item {
            Value::Str(value) => Ok(value.as_str().to_string()),
            _ => Err(format!(
                "patch ledger field '{name}' at sequence {seq} must contain only strings"
            )),
        })
        .collect();
    parsed
}

fn validate_functions(functions: &[String]) -> Result<(), String> {
    if functions.is_empty() || functions.len() > MAX_FUNCTIONS_PER_PATCH {
        return Err(format!(
            "patch must declare 1..={MAX_FUNCTIONS_PER_PATCH} functions"
        ));
    }
    let mut unique = BTreeSet::new();
    for function in functions {
        if function.len() > MAX_IDENTIFIER_BYTES
            || !function.split('.').all(is_language_identifier)
            || function.contains('/')
            || function.contains('\\')
            || function.split('.').any(|part| part == "..")
        {
            return Err(format!("unsafe patch function identifier '{function}'"));
        }
        if !unique.insert(function) {
            return Err(format!("duplicate patch function identifier '{function}'"));
        }
    }
    Ok(())
}

fn validate_module_identifier(module: &str) -> Result<(), String> {
    if module.len() > MAX_IDENTIFIER_BYTES
        || !is_language_identifier(module)
        || module.contains('/')
        || module.contains('\\')
        || module == "."
        || module == ".."
        || Path::new(module).is_absolute()
    {
        return Err(format!("unsafe patch module identifier '{module}'"));
    }
    Ok(())
}

fn validate_patch_identifier(id: &str) -> Result<(), String> {
    let Some((sequence, digest)) = id.strip_prefix('p').and_then(|rest| rest.split_once('-'))
    else {
        return Err(format!("unsafe patch identifier '{id}'"));
    };
    if id.len() > MAX_IDENTIFIER_BYTES
        || sequence.len() < 4
        || !sequence.bytes().all(|byte| byte.is_ascii_digit())
        || digest.len() != 16
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || Path::new(id).is_absolute()
    {
        return Err(format!("unsafe patch identifier '{id}'"));
    }
    Ok(())
}

fn validate_run_identifier(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > MAX_IDENTIFIER_BYTES
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("patch ledger run id has an unsafe format".into());
    }
    Ok(())
}

fn validate_timestamp(timestamp: &str) -> Result<(), String> {
    let bytes = timestamp.as_bytes();
    let punctuation = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (23, b'Z'),
    ];
    if bytes.len() != 24
        || punctuation
            .iter()
            .any(|(index, byte)| bytes[*index] != *byte)
        || bytes.iter().enumerate().any(|(index, byte)| {
            !punctuation.iter().any(|(position, _)| position == &index) && !byte.is_ascii_digit()
        })
    {
        return Err("patch ledger timestamp is not canonical UTC ISO-8601".into());
    }
    Ok(())
}

fn validate_bounded_text(value: &str, max_bytes: usize, label: &str) -> Result<(), String> {
    if value.len() > max_bytes {
        Err(format!("{label} exceeds the {max_bytes}-byte limit"))
    } else {
        Ok(())
    }
}

fn is_language_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(first) if first == b'_' || first.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
}

fn patch_id(seq: u64, digest: &str) -> String {
    format!("p{seq:04}-{}", &digest[..16])
}

fn chain_seed() -> [u8; 32] {
    Sha256::digest(b"sema.patch-ledger-chain-seed/v1").into()
}

fn chain_hash(previous: &[u8; 32], unsigned_json: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(LEDGER_CHAIN_DOMAIN);
    hash.update(previous);
    hash.update(unsigned_json.as_bytes());
    hash.finalize().into()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hash_hex(&Sha256::digest(bytes).into())
}

fn hash_hex(hash: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in hash {
        output.push(char::from(HEX[(byte >> 4) as usize]));
        output.push(char::from(HEX[(byte & 0x0f) as usize]));
    }
    output
}

fn decode_hash(value: &str, field: &str, seq: u64) -> Result<[u8; 32], String> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(format!(
            "patch ledger field '{field}' at sequence {seq} must be 64 lowercase hex digits"
        ));
    }
    let mut decoded = [0_u8; 32];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        decoded[index] = (hex_digit(pair[0]) << 4) | hex_digit(pair[1]);
    }
    Ok(decoded)
}

fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => unreachable!("validated lowercase hexadecimal digit"),
    }
}

fn entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
    }
}

fn canonical_real_directory(path: &Path, label: &str) -> Result<PathBuf, String> {
    let before = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if is_link(&before) || !before.is_dir() {
        return Err(format!(
            "{label} must be a real directory: {}",
            path.display()
        ));
    }
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("cannot canonicalize {label} {}: {error}", path.display()))?;
    let after = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot reinspect {label} {}: {error}", path.display()))?;
    if is_link(&after) || !after.is_dir() || !same_file(&before, &after) {
        return Err(format!(
            "{label} changed while being resolved: {}",
            path.display()
        ));
    }
    Ok(canonical)
}

fn canonical_child_directory(path: &Path, boundary: &Path, label: &str) -> Result<PathBuf, String> {
    let directory = canonical_real_directory(path, label)?;
    if !directory.starts_with(boundary) {
        return Err(format!(
            "{label} escapes the project root: {} is outside {}",
            directory.display(),
            boundary.display()
        ));
    }
    Ok(directory)
}

fn create_private_directory(path: &Path, label: &str) -> Result<(), String> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("cannot create {label} {}: {error}", path.display())),
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if is_link(&metadata) || !metadata.is_dir() {
        return Err(format!(
            "{label} must be a real directory: {}",
            path.display()
        ));
    }
    secure_directory(path)
}

fn verify_named_regular(
    path: &Path,
    boundary: &Path,
    metadata: &Metadata,
    single_link: bool,
    label: &str,
) -> Result<(), String> {
    if is_link(metadata) || !metadata.is_file() {
        return Err(format!(
            "{label} must be a regular file: {}",
            path.display()
        ));
    }
    verify_single_link(metadata, path, single_link)?;
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("cannot canonicalize {label} {}: {error}", path.display()))?;
    if !canonical.starts_with(boundary) || canonical.parent() != Some(boundary) {
        return Err(format!(
            "{label} escapes the patch store: {} is outside {}",
            canonical.display(),
            boundary.display()
        ));
    }
    Ok(())
}

fn verify_open_binding(
    file: &File,
    path: &Path,
    boundary: &Path,
    expected_bytes: Option<u64>,
    single_link: bool,
    label: &str,
) -> Result<(), String> {
    let open = file
        .metadata()
        .map_err(|error| format!("cannot inspect open {label} {}: {error}", path.display()))?;
    let named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot reinspect {label} {}: {error}", path.display()))?;
    verify_named_regular(path, boundary, &named, single_link, label)?;
    if !same_file(&open, &named) {
        return Err(format!("{label} path was replaced: {}", path.display()));
    }
    verify_single_link(&open, path, single_link)?;
    if let Some(expected) = expected_bytes {
        if open.len() != expected || named.len() != expected {
            return Err(format!(
                "{label} size changed: expected {expected}, open={}, path={}",
                open.len(),
                named.len()
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn is_link(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(unix)]
fn same_file(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(windows)]
fn same_file(left: &Metadata, right: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    left.volume_serial_number() == right.volume_serial_number()
        && left.file_index() == right.file_index()
}

#[cfg(not(any(unix, windows)))]
fn same_file(_left: &Metadata, _right: &Metadata) -> bool {
    false
}

#[cfg(unix)]
fn verify_single_link(metadata: &Metadata, path: &Path, required: bool) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if required && metadata.nlink() != 1 {
        return Err(format!(
            "patch artifact has unexpected hard links: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn verify_single_link(metadata: &Metadata, path: &Path, required: bool) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    if required && metadata.number_of_links() != Some(1) {
        return Err(format!(
            "patch artifact has unexpected hard links: {}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn verify_single_link(_metadata: &Metadata, _path: &Path, required: bool) -> Result<(), String> {
    if required {
        Err("patch artifact identity verification is unsupported on this platform".into())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn secure_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let directory = File::open(path)
        .map_err(|error| format!("cannot open patch directory {}: {error}", path.display()))?;
    let open = directory
        .metadata()
        .map_err(|error| format!("cannot inspect patch directory {}: {error}", path.display()))?;
    let named = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot reinspect patch directory {}: {error}",
            path.display()
        )
    })?;
    if !open.is_dir() || !named.is_dir() || is_link(&named) || !same_file(&open, &named) {
        return Err(format!(
            "patch directory path was replaced: {}",
            path.display()
        ));
    }
    directory
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("cannot secure patch directory {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn secure_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn secure_open_file(file: &File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("cannot secure patch file {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn secure_open_file(_file: &File, _path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_grammars_reject_paths_and_traversal() {
        for module in [
            "../main",
            "/main",
            "main/child",
            "main\\child",
            ".",
            "..",
            "",
        ] {
            assert!(
                validate_module_identifier(module).is_err(),
                "accepted {module:?}"
            );
        }
        for id in [
            "../p0001-deadbeefdeadbeef",
            "/p0001-deadbeefdeadbeef",
            "p1-deadbeefdeadbeef",
            "p0001-DEADBEEFDEADBEEF",
            "p0001-deadbeef",
        ] {
            assert!(validate_patch_identifier(id).is_err(), "accepted {id:?}");
        }
        assert!(validate_module_identifier("main_2").is_ok());
        assert!(validate_patch_identifier("p0001-deadbeefdeadbeef").is_ok());
    }

    #[test]
    fn record_count_and_line_bounds_precede_record_decoding() {
        let too_many = "{}\n".repeat(MAX_LEDGER_RECORDS + 1);
        assert!(parse_ledger(too_many.as_bytes())
            .unwrap_err()
            .contains("record limit"));
        let long = format!("{}\n", " ".repeat(MAX_LEDGER_LINE_BYTES + 1));
        assert!(parse_ledger(long.as_bytes())
            .unwrap_err()
            .contains("line limit"));
    }
}
