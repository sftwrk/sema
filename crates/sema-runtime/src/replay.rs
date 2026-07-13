//! Deterministic replay evidence (PRODUCTION-READINESS §W1 exit gate:
//! "deterministic replay reaches the same event digests").
//!
//! A run's **replay digest** is an order-preserving SHA-256 fold over the
//! replay-stable projection of its validated journal, bound to the
//! content-derived source-set digest when the run pinned an immutable source
//! snapshot. Two same-seed runs of a deterministic program produce equal
//! digests; a source or behavior change produces a different one.
//!
//! # Replay-stable field contract (`sema.replay-digest/v2`)
//!
//! Every journal event contributes `seq`, `kind`, and all remaining fields
//! **except** the volatile set, which is excluded by name:
//!
//! - `ts` — the epoch wall-time envelope on every record;
//! - `time` — the ISO-8601 wall time on decision/modification/run.start/
//!   run.end records;
//! - `prev`, `hash` — the SHA-256 audit chain (it hashes wall-time bytes, so
//!   it can never be replay-stable);
//! - `run_id` — a run's identity is fresh by design (also excludes circuit
//!   frame `run_id` fields);
//! - defensively, any field named `duration` or `wall_time`, or ending in
//!   `_ms` or `_ns` — measured time must never silently break replay
//!   equality if a future record grows a latency field.
//!
//! Retained fields are folded in **event order**; within one event they are
//! canonically ordered (`seq`, `kind`, then remaining keys sorted bytewise)
//! and type-tagged/length-prefixed, so no field concatenation can collide.
//! Nested dictionary keys reuse the typed-map v2 key codec before sorting and
//! folding, keeping values such as integer `1` and string `"1"` distinct.
//! Journal reading reuses the exact validated event model of the debug
//! service — bounded lines, contiguous sequence, verified SHA-256 chain —
//! and, when a source snapshot is present, `DebugRun::open` has already
//! re-verified every pinned source byte, recomputed each content-derived
//! source ID, and checked the origin lineage before any event is digested.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::debug_web::{field, DebugRun, ValidatedEvent};
use crate::value::Value;

const REPLAY_DIGEST_DOMAIN: &str = "sema.replay-digest/v2";
/// Aligned with the debug service's JSON depth ceiling.
const MAX_CANONICAL_DEPTH: usize = 64;

/// One run's replay evidence digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayDigest {
    /// Hex SHA-256 over the domain-separated replay-stable projection.
    pub digest: String,
    /// Number of validated journal events folded into the digest.
    pub event_count: u64,
    /// The manifest's content-derived source-set digest when the run pinned
    /// an immutable source snapshot; `None` when capture was off.
    pub source_set_digest: Option<String>,
}

/// A baseline digest compared against one fresh re-execution.
#[derive(Debug)]
pub struct ReplayComparison {
    pub baseline: ReplayDigest,
    pub replay: ReplayDigest,
    pub replay_run_dir: PathBuf,
}

impl ReplayComparison {
    pub fn matches(&self) -> bool {
        self.baseline.digest == self.replay.digest
    }
}

fn volatile_field(name: &str) -> bool {
    matches!(
        name,
        "ts" | "time" | "prev" | "hash" | "run_id" | "duration" | "wall_time"
    ) || name.ends_with("_ms")
        || name.ends_with("_ns")
}

/// Compute the replay digest of one atomically sealed completed run directory
/// without executing any Sema code. Validates the manifest, the SHA-256
/// journal chain, and — when pinned — every immutable source byte with
/// recomputed content IDs; any mismatch is a typed error, never a digest.
pub fn run_evidence_digest(run_dir: &Path) -> Result<ReplayDigest, String> {
    let run = DebugRun::open_for_replay(run_dir)?;
    let manifest_text = std::str::from_utf8(run.manifest_bytes())
        .map_err(|_| "run manifest is not valid UTF-8".to_string())?;
    let manifest = crate::json::parse(manifest_text)
        .map_err(|error| format!("invalid run manifest JSON: {error}"))?;
    let source_set_digest = match field(&manifest, "execution_provenance")? {
        None => None,
        Some(provenance) => {
            let source_set = field(&provenance, "source_set")?
                .ok_or_else(|| "execution provenance is missing its source set".to_string())?;
            let Some(Value::Str(digest)) = field(&source_set, "sha256")? else {
                return Err("execution provenance source-set digest must be a string".into());
            };
            Some(digest.to_string())
        }
    };

    let mut digest = Sha256::new();
    digest.update(REPLAY_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    match &source_set_digest {
        Some(source_set) => {
            digest.update(b"S");
            update_bytes(&mut digest, source_set.as_bytes());
        }
        None => digest.update(b"A"),
    }
    let summary = run.scan_replayable_events(|event, _| fold_event(&mut digest, event))?;
    digest.update(b"C");
    digest.update(summary.events.to_be_bytes());
    Ok(ReplayDigest {
        digest: hex(digest.finalize()),
        event_count: summary.events,
        source_set_digest,
    })
}

/// Re-run `project_dir` and compare its fresh run digest against the
/// baseline recorded in `against`. The baseline is digested first, so a
/// tampered or truncated baseline fails before any code executes.
#[cfg(feature = "no-journal")]
pub fn replay_project_against(
    _project_dir: &Path,
    _against: &Path,
) -> Result<ReplayComparison, String> {
    Err("JournalUnavailable: replay requires a Sema binary with journaling".into())
}

#[cfg(not(feature = "no-journal"))]
pub fn replay_project_against(
    project_dir: &Path,
    against: &Path,
) -> Result<ReplayComparison, String> {
    let baseline = run_evidence_digest(against)?;
    let outcome = crate::loader::run_project(project_dir)?;
    let replay_run_dir = outcome
        .journal_path
        .parent()
        .ok_or_else(|| "replay run journal has no parent directory".to_string())?
        .to_path_buf();
    let replay = run_evidence_digest(&replay_run_dir)?;
    Ok(ReplayComparison {
        baseline,
        replay,
        replay_run_dir,
    })
}

fn fold_event(digest: &mut Sha256, event: &ValidatedEvent) -> Result<(), String> {
    digest.update(b"E");
    digest.update(event.seq.to_be_bytes());
    let kind = match event.fields.get("kind") {
        Some(Value::Str(kind)) => kind,
        Some(_) => return Err("journal event kind must be a string".into()),
        None => return Err("journal event is missing its kind".into()),
    };
    update_bytes(digest, kind.as_bytes());
    // The bounded event decoder retains JSON's string keys directly in their
    // bytewise BTreeMap order, so replay folds the one validated model without
    // constructing or sorting a second runtime dictionary.
    for (name, value) in &event.fields {
        if matches!(name.as_str(), "kind" | "seq") || volatile_field(name) {
            continue;
        }
        update_bytes(digest, name.as_bytes());
        canonical_value(digest, value, 0)?;
    }
    Ok(())
}

/// Deterministic, type-tagged, length-prefixed encoding of one retained
/// journal value. Dictionaries fold with bytewise-sorted keys; values that
/// only arise through the tagged interchange codec (BigInt, Rational, tuples)
/// delegate to the runtime's canonical bounded JSON encoding, which has its
/// own golden-format tests. Anything else is a typed failure — the digest
/// never silently skips content.
fn canonical_value(digest: &mut Sha256, value: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_CANONICAL_DEPTH {
        return Err(format!(
            "journal value nesting exceeds the {MAX_CANONICAL_DEPTH}-level replay limit"
        ));
    }
    match value {
        Value::None => digest.update(b"n"),
        Value::Bool(value) => {
            digest.update(b"b");
            digest.update([u8::from(*value)]);
        }
        Value::Int(value) => {
            digest.update(b"i");
            digest.update(value.to_be_bytes());
        }
        Value::Float(value) => {
            digest.update(b"f");
            digest.update(value.to_bits().to_be_bytes());
        }
        Value::Str(value) => {
            digest.update(b"s");
            update_bytes(digest, value.as_bytes());
        }
        Value::List(items) => {
            let items = items.borrow();
            digest.update(b"l");
            digest.update((items.len() as u64).to_be_bytes());
            for item in items.iter() {
                canonical_value(digest, item, depth + 1)?;
            }
        }
        Value::Dict(entries) => {
            let entries = entries.borrow();
            let mut sorted = Vec::with_capacity(entries.len());
            for (key, value) in entries.entries() {
                let key = crate::json::try_to_json_key(key)
                    .map_err(|error| format!("journal dictionary key is not encodable: {error}"))?;
                sorted.push((key, value));
            }
            sorted.sort_unstable_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
            digest.update(b"d");
            digest.update((sorted.len() as u64).to_be_bytes());
            for (key, value) in &sorted {
                update_bytes(digest, key.as_bytes());
                canonical_value(digest, value, depth + 1)?;
            }
        }
        other => {
            digest.update(b"j");
            let encoded = crate::json::try_to_json(other)
                .map_err(|error| format!("journal value is not replay-encodable: {error}"))?;
            update_bytes(digest, encoded.as_bytes());
        }
    }
    Ok(())
}

fn update_bytes(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_be_bytes());
    digest.update(bytes);
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use super::*;
    use crate::dict::DictVal;

    fn nested_map_digest(key: Value) -> Vec<u8> {
        let mut map = DictVal::new();
        map.try_insert(key, Value::str("value")).unwrap();
        let value = Value::Dict(Rc::new(RefCell::new(map)));
        let mut digest = Sha256::new();
        canonical_value(&mut digest, &value, 0).unwrap();
        digest.finalize().to_vec()
    }

    #[test]
    fn nested_dictionary_key_domains_cannot_collide_in_replay_digest() {
        assert_ne!(
            nested_map_digest(Value::str("1")),
            nested_map_digest(Value::Int(1))
        );
        assert_ne!(
            nested_map_digest(Value::str("true")),
            nested_map_digest(Value::Bool(true))
        );
    }

    fn event_digest(fields: BTreeMap<String, Value>) -> Vec<u8> {
        let event = ValidatedEvent {
            seq: 7,
            chain_hash: [0; 32],
            fields,
        };
        let mut digest = Sha256::new();
        fold_event(&mut digest, &event).unwrap();
        digest.finalize().to_vec()
    }

    #[test]
    fn top_level_event_map_preserves_replay_projection_semantics() {
        let base = BTreeMap::from([
            ("seq".into(), Value::Int(7)),
            ("kind".into(), Value::str("observation")),
            ("value".into(), Value::Int(42)),
            ("ts".into(), Value::Float(1.0)),
            ("run_id".into(), Value::str("first")),
        ]);
        let mut volatile_change = base.clone();
        volatile_change.insert("ts".into(), Value::Float(9.0));
        volatile_change.insert("run_id".into(), Value::str("second"));
        assert_eq!(event_digest(base.clone()), event_digest(volatile_change));

        let mut retained_change = base;
        retained_change.insert("value".into(), Value::Int(43));
        assert_ne!(
            event_digest(retained_change),
            event_digest(BTreeMap::from([
                ("seq".into(), Value::Int(7)),
                ("kind".into(), Value::str("observation")),
                ("value".into(), Value::Int(42)),
            ]))
        );
    }
}
