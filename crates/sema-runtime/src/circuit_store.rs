//! Durable circuit store helpers and CLI-facing run administration.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_RUN_NONCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) fn new_run_id(symbol: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let nonce = NEXT_RUN_NONCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "{}-{nanos:x}-{:08x}-{nonce:016x}",
        symbol.replace('_', "-"),
        std::process::id()
    )
}

pub(crate) fn atomic_write(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text).map_err(|error| error.to_string())?;
    fs::rename(tmp, path).map_err(|error| error.to_string())
}

pub fn list_runs(root: &Path) -> Result<Vec<String>, String> {
    let dir = root.join(".sema/runs");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut runs = fs::read_dir(dir)
        .map_err(|error| error.to_string())?
        .flatten()
        .filter(|entry| entry.path().join("state.json").is_file())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    runs.sort();
    Ok(runs)
}

pub fn show_run(root: &Path, run_id: &str) -> Result<String, String> {
    if !safe_id(run_id) {
        return Err("invalid circuit run id".to_string());
    }
    fs::read_to_string(root.join(".sema/runs").join(run_id).join("state.json"))
        .map_err(|error| error.to_string())
}

pub fn cancel_run(root: &Path, run_id: &str) -> Result<(), String> {
    let state = show_run(root, run_id)?;
    if state.contains("\"status\":\"complete\"") {
        return Err("terminal circuit runs cannot be cancelled".to_string());
    }
    if state.contains("\"status\":\"cancelled\"") {
        return Ok(());
    }
    let path = root.join(".sema/runs").join(run_id).join("state.json");
    let mut cancelled = state;
    for status in [
        "pending",
        "running",
        "awaiting_signal",
        "suspended",
        "failed",
    ] {
        cancelled = cancelled.replace(
            &format!("\"status\":\"{status}\""),
            "\"status\":\"cancelled\"",
        );
    }
    atomic_write(&path, &cancelled)?;
    let journal = root
        .join(".sema/runs")
        .join(run_id)
        .join("journal/0000.jsonl");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(journal)
        .map_err(|error| error.to_string())?;
    file.write_all(b"{\"kind\":\"circuit.cancelled\"}\n")
        .map_err(|error| error.to_string())
}
