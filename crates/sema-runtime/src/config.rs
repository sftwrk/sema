//! Project configuration + smart defaults (LANGUAGE §5.38).
//!
//! An optional `sema.toml` at the project root tunes the runtime without any
//! code change: the model that backs each capability, engine parameters
//! (seed/temperature), and the long-stream compaction defaults. Everything has a
//! sensible default so a project with *no* config still runs well out of the box;
//! the file only exists to override. Values are also readable from a program via
//! `config.get("section.key")`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::journal::{JournalLevel, DEFAULT_RETENTION_DAYS};

/// How an accepted self-heal patch is applied (§5.11) — the explicit design
/// choice for how far the runtime may modify itself:
/// - `Staged`     — record + stage for an external governed deploy (no live change).
/// - `Live`       — hot-swap the running code **in-process only** (ephemeral: a
///                  restart reverts to the base source; nothing is persisted).
/// - `Persistent` — hot-swap in-process **and** durably record the patch in the
///                  ledger so it is replayed at every subsequent load.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HealApply {
    Staged,
    Live,
    Persistent,
}

impl HealApply {
    pub fn parse(s: &str) -> HealApply {
        match s.trim().to_ascii_lowercase().as_str() {
            "live" | "inprocess" | "in-process" | "ephemeral" => HealApply::Live,
            "persistent" | "persist" | "durable" => HealApply::Persistent,
            _ => HealApply::Staged,
        }
    }
    /// May the runtime hot-swap running code at all?
    pub fn allows_live(self) -> bool {
        !matches!(self, HealApply::Staged)
    }
    /// Are applied patches written to the durable ledger + replayed at load?
    pub fn persists(self) -> bool {
        matches!(self, HealApply::Persistent)
    }
    pub fn label(self) -> &'static str {
        match self {
            HealApply::Staged => "staged",
            HealApply::Live => "live",
            HealApply::Persistent => "persistent",
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub seed: u64,
    pub temperature: f64,
    pub stream_window: usize,
    pub stream_budget: usize,
    /// capability (embed/generate/summarize/ocr/vision/stt/tts) -> model id.
    pub models: BTreeMap<String, String>,
    /// Audit-trail verbosity preset (§6.5): `[journal] level = ...`. Default
    /// `standard` — decision-traceable at low overhead; `audit` for compliance.
    pub journal_level: JournalLevel,
    /// Log retention target in days (EU AI Act Art. 26(6): >= 6 months).
    pub retention_days: u32,
    /// Self-healing patch application mode (§5.11): `staged` (default) | `live`
    /// (in-process, ephemeral) | `persistent` (in-process + durable ledger). A
    /// loud, explicit opt-in — the frontier. `[heal] apply = "..."`.
    pub heal_apply: HealApply,
    /// Flattened `section.key -> value` for `config.get`.
    pub values: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Config {
        // Smart defaults: the built-in deterministic engine backs text/embedding;
        // multimodal capabilities name their intended small default model (loaded
        // by the corresponding adapter when a real backend is configured, §5.38).
        let mut models = BTreeMap::new();
        for (cap, id) in [
            ("embed", "builtin-hash-embed"),
            ("generate", "builtin-mock (or GGUF via real-model)"),
            ("summarize", "builtin-extractive"),
            ("ocr", "default-ocr-small"),
            ("vision", "default-vision-small"),
            ("stt", "default-stt-small"),
            ("tts", "default-tts-small"),
        ] {
            models.insert(cap.to_string(), id.to_string());
        }
        Config {
            seed: 0x5E4A_0001,
            temperature: 0.0,
            stream_window: 1000,
            stream_budget: 4000,
            models,
            journal_level: JournalLevel::Standard,
            retention_days: DEFAULT_RETENTION_DAYS,
            heal_apply: HealApply::Staged,
            values: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Load `<root>/sema.toml` over the defaults; missing file ⇒ defaults.
    pub fn load(root: &Path) -> Config {
        let mut cfg = Config::default();
        let path = root.join("sema.toml");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return cfg;
        };
        let flat = parse_ini(&text);
        for (k, v) in &flat {
            match k.as_str() {
                "engine.seed" => {
                    if let Ok(n) = v.parse() {
                        cfg.seed = n;
                    }
                }
                "engine.temperature" => {
                    if let Ok(f) = v.parse() {
                        cfg.temperature = f;
                    }
                }
                "stream.window" => {
                    if let Ok(n) = v.parse() {
                        cfg.stream_window = n;
                    }
                }
                "stream.budget" => {
                    if let Ok(n) = v.parse() {
                        cfg.stream_budget = n;
                    }
                }
                "journal.level" => cfg.journal_level = JournalLevel::parse(v),
                "journal.retention_days" => {
                    if let Ok(n) = v.parse() {
                        cfg.retention_days = n;
                    }
                }
                // `[heal] apply = "staged" | "live" | "persistent"`.
                "heal.apply" => cfg.heal_apply = HealApply::parse(v),
                _ => {
                    if let Some(cap) = k.strip_prefix("models.") {
                        cfg.models.insert(cap.to_string(), v.clone());
                    }
                }
            }
        }
        cfg.values = flat;
        cfg
    }
}

/// A tiny TOML-subset parser: `[section]` headers and `key = value` lines,
/// flattened to `section.key`. Values are unquoted (strings lose their quotes).
/// No dependency — enough for a small config file.
fn parse_ini(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            let full = if section.is_empty() { key.to_string() } else { format!("{section}.{key}") };
            out.insert(full, val);
        }
    }
    out
}
