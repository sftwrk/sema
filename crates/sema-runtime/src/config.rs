//! Project configuration + smart defaults (LANGUAGE §5.38).
//!
//! An optional `sema.toml` at the project root tunes the runtime without any
//! code change. Missing is the only condition that selects defaults: a present
//! file is opened without following links, read through a bounded descriptor,
//! and parsed strictly before any project code executes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::journal::{JournalLevel, DEFAULT_RETENTION_DAYS};

const CONFIG_MAX_BYTES: u64 = 256 * 1024;
const CONFIG_MAX_ENTRIES: usize = 1024;
const CONFIG_MAX_NESTING: usize = 8;
const CONFIG_MAX_STRING_BYTES: usize = 64 * 1024;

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
    /// Immutable source/debug snapshot capture. This is deliberately opt-in:
    /// `[journal] source_capture = true` (or `SEMA_DEBUG_SOURCE=1` in the
    /// environment). `journal.level = "off"` overrides it; the default does
    /// zero capture work.
    pub source_capture: bool,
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
            source_capture: false,
            retention_days: DEFAULT_RETENTION_DAYS,
            heal_apply: HealApply::Staged,
            values: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Load `<root>/sema.toml` over defaults; a genuinely missing file is the
    /// only case that returns defaults.
    pub fn load(root: &Path) -> Result<Config, String> {
        let Some(text) = read_config(root)? else {
            return Ok(Config::default());
        };
        let flat = parse_config(&text)?;
        let mut cfg = Config::default();
        for (key, value) in &flat {
            match key.as_str() {
                "engine.seed" => cfg.seed = non_negative_integer(key, value)? as u64,
                "engine.temperature" => {
                    cfg.temperature = finite_number(key, value)?;
                }
                "stream.window" => cfg.stream_window = positive_size(key, value)?,
                "stream.budget" => cfg.stream_budget = positive_size(key, value)?,
                "journal.level" => cfg.journal_level = journal_level(key, value)?,
                "journal.source_capture" => cfg.source_capture = boolean(key, value)?,
                "journal.retention_days" => {
                    let days = positive_integer(key, value)?;
                    cfg.retention_days = u32::try_from(days)
                        .map_err(|_| format!("sema.toml setting '{key}' exceeds u32"))?;
                }
                "heal.apply" => cfg.heal_apply = heal_apply(key, value)?,
                unknown if is_security_setting(unknown, "journal") => {
                    return Err(format!(
                        "unknown security-critical sema.toml setting '{unknown}'"
                    ));
                }
                unknown if is_security_setting(unknown, "heal") => {
                    return Err(format!(
                        "unknown security-critical sema.toml setting '{unknown}'"
                    ));
                }
                _ => {
                    if let Some(capability) = key.strip_prefix("models.") {
                        cfg.models.insert(
                            capability.to_string(),
                            string_value(key, value)?.to_string(),
                        );
                    }
                }
            }
        }
        cfg.values = flat
            .into_iter()
            .map(|(key, value)| (key, value.text()))
            .collect();
        Ok(cfg)
    }
}

/// Fail-closed `SEMA_DEBUG_SOURCE` parse: `1` opts into immutable source
/// capture for this process, unset/empty/`0` leave the config decision alone,
/// and any other value is a loud error — never a silent no-op.
pub(crate) fn debug_source_env() -> Result<bool, String> {
    match std::env::var("SEMA_DEBUG_SOURCE") {
        Ok(value) => match value.as_str() {
            "" | "0" => Ok(false),
            "1" => Ok(true),
            other => Err(format!(
                "SEMA_DEBUG_SOURCE must be \"0\" or \"1\", not {other:?}"
            )),
        },
        Err(std::env::VarError::NotPresent) => Ok(false),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("SEMA_DEBUG_SOURCE must be valid unicode (\"0\" or \"1\")".into())
        }
    }
}

#[derive(Clone)]
enum Scalar {
    String(String),
    Integer(i64, String),
    Float(f64, String),
    Boolean(bool),
}

impl Scalar {
    fn text(self) -> String {
        match self {
            Scalar::String(value) => value,
            Scalar::Integer(_, text) | Scalar::Float(_, text) => text,
            Scalar::Boolean(value) => value.to_string(),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Scalar::String(_) => "string",
            Scalar::Integer(_, _) => "integer",
            Scalar::Float(_, _) => "float",
            Scalar::Boolean(_) => "boolean",
        }
    }
}

fn read_config(root: &Path) -> Result<Option<String>, String> {
    let root_metadata = fs::symlink_metadata(root)
        .map_err(|error| format!("cannot inspect project root {}: {error}", root.display()))?;
    if is_link(&root_metadata) || !root_metadata.is_dir() {
        return Err(format!(
            "project root must be a regular non-symlink directory: {}",
            root.display()
        ));
    }
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        format!(
            "cannot canonicalize project root {}: {error}",
            root.display()
        )
    })?;
    let canonical_root_metadata = fs::symlink_metadata(&canonical_root).map_err(|error| {
        format!(
            "cannot revalidate project root {}: {error}",
            canonical_root.display()
        )
    })?;
    if !same_file_identity(&root_metadata, &canonical_root_metadata) {
        return Err(format!(
            "project root changed during config loading: {}",
            root.display()
        ));
    }

    let path = canonical_root.join("sema.toml");
    let path_metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot inspect project config {}: {error}",
                path.display()
            ));
        }
    };
    if is_link(&path_metadata) {
        return Err(format!(
            "project config must not be a symlink: {}",
            path.display()
        ));
    }
    validate_config_metadata(&path, &path_metadata)?;
    ensure_canonical_in_root(&path, &canonical_root)?;

    let mut file = open_read_no_follow(&path)
        .map_err(|error| format!("cannot open project config {}: {error}", path.display()))?;
    let open_metadata = file.metadata().map_err(|error| {
        format!(
            "cannot inspect open project config {}: {error}",
            path.display()
        )
    })?;
    validate_config_metadata(&path, &open_metadata)?;
    if !same_file_identity(&path_metadata, &open_metadata)
        || path_metadata.len() != open_metadata.len()
    {
        return Err(format!(
            "project config changed while it was opened: {}",
            path.display()
        ));
    }

    let mut bytes = Vec::with_capacity(open_metadata.len() as usize);
    file.by_ref()
        .take(CONFIG_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read project config {}: {error}", path.display()))?;
    if bytes.len() as u64 > CONFIG_MAX_BYTES {
        return Err(format!(
            "project config exceeds {CONFIG_MAX_BYTES} bytes while reading: {}",
            path.display()
        ));
    }
    if bytes.len() as u64 != open_metadata.len() {
        return Err(format!(
            "project config size changed while it was read: {}",
            path.display()
        ));
    }

    let final_open_metadata = file.metadata().map_err(|error| {
        format!(
            "cannot revalidate open project config {}: {error}",
            path.display()
        )
    })?;
    let final_path_metadata = fs::symlink_metadata(&path).map_err(|error| {
        format!(
            "cannot revalidate project config {}: {error}",
            path.display()
        )
    })?;
    if is_link(&final_path_metadata)
        || !same_file_identity(&open_metadata, &final_open_metadata)
        || !same_file_identity(&open_metadata, &final_path_metadata)
        || open_metadata.len() != final_open_metadata.len()
        || open_metadata.len() != final_path_metadata.len()
    {
        return Err(format!(
            "project config changed while it was read: {}",
            path.display()
        ));
    }
    ensure_canonical_in_root(&path, &canonical_root)?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| format!("project config is not valid UTF-8: {error}"))
}

fn validate_config_metadata(path: &Path, metadata: &Metadata) -> Result<(), String> {
    if is_link(metadata) || !metadata.is_file() {
        return Err(format!(
            "project config must be a regular non-symlink file: {}",
            path.display()
        ));
    }
    if metadata.len() > CONFIG_MAX_BYTES {
        return Err(format!(
            "project config exceeds {CONFIG_MAX_BYTES} bytes: {} ({} bytes)",
            path.display(),
            metadata.len()
        ));
    }
    Ok(())
}

fn ensure_canonical_in_root(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let canonical = fs::canonicalize(path).map_err(|error| {
        format!(
            "cannot canonicalize project config {}: {error}",
            path.display()
        )
    })?;
    if !canonical.starts_with(root) {
        return Err(format!(
            "project config escapes project root: {} is outside {}",
            canonical.display(),
            root.display()
        ));
    }
    Ok(canonical)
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
fn open_read_no_follow(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

#[cfg(unix)]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(windows)]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    left.volume_serial_number() == right.volume_serial_number()
        && left.file_index() == right.file_index()
}

#[cfg(not(any(unix, windows)))]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    left.is_file() == right.is_file()
        && left.is_dir() == right.is_dir()
        && left.len() == right.len()
        && left.modified().ok() == right.modified().ok()
}

fn parse_config(text: &str) -> Result<BTreeMap<String, Scalar>, String> {
    let mut flat = BTreeMap::new();
    let mut tables = BTreeSet::new();
    let mut explicit_tables = BTreeSet::new();
    let mut section = Vec::new();
    let mut entries = 0;
    for (line_index, raw) in text.lines().enumerate() {
        let line_number = line_index + 1;
        let line = strip_comment(raw, line_number)?.trim();
        if line.is_empty() {
            continue;
        }
        entries += 1;
        if entries > CONFIG_MAX_ENTRIES {
            return Err(format!(
                "sema.toml exceeds maximum {CONFIG_MAX_ENTRIES} entries"
            ));
        }
        if line.starts_with('[') {
            section = parse_section(line, line_number)?;
            register_table(
                &section,
                true,
                line_number,
                &flat,
                &mut tables,
                &mut explicit_tables,
            )?;
            continue;
        }

        let (key, value) = split_assignment(line, line_number)?;
        let mut path = section.clone();
        path.extend(parse_path(key, line_number)?);
        if path.len().saturating_sub(1) > CONFIG_MAX_NESTING {
            return Err(format!(
                "sema.toml exceeds maximum nesting depth {CONFIG_MAX_NESTING} at line {line_number}"
            ));
        }
        register_parent_tables(&path, line_number, &flat, &mut tables)?;
        let full = path.join(".");
        if full.len() > CONFIG_MAX_STRING_BYTES {
            return Err(format!(
                "sema.toml key exceeds maximum {CONFIG_MAX_STRING_BYTES} bytes"
            ));
        }
        if tables.contains(&full) {
            return Err(format!(
                "invalid sema.toml line {line_number}: '{full}' is already a table"
            ));
        }
        let value = parse_scalar(value, &full, line_number)?;
        if flat.insert(full.clone(), value).is_some() {
            return Err(format!(
                "duplicate key '{full}' in sema.toml at line {line_number}"
            ));
        }
    }
    Ok(flat)
}

fn strip_comment(line: &str, line_number: usize) -> Result<&str, String> {
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if character == '\\' => escaped = true,
            Some(active) if character == active => quote = None,
            Some(_) => {}
            None if matches!(character, '"' | '\'') => quote = Some(character),
            None if character == '#' => return Ok(&line[..index]),
            None => {}
        }
    }
    if quote.is_some() {
        return Err(format!(
            "invalid sema.toml line {line_number}: unterminated string"
        ));
    }
    Ok(line)
}

fn parse_section(line: &str, line_number: usize) -> Result<Vec<String>, String> {
    if line.starts_with("[[") || !line.ends_with(']') {
        return Err(format!(
            "invalid sema.toml line {line_number}: expected [section]"
        ));
    }
    let inner = &line[1..line.len() - 1];
    let path = parse_path(inner, line_number)?;
    if path.len() > CONFIG_MAX_NESTING {
        return Err(format!(
            "sema.toml exceeds maximum nesting depth {CONFIG_MAX_NESTING} at line {line_number}"
        ));
    }
    Ok(path)
}

fn parse_path(raw: &str, line_number: usize) -> Result<Vec<String>, String> {
    let mut path = Vec::new();
    for component in raw.split('.') {
        let component = component.trim();
        if component.is_empty()
            || !component
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(format!(
                "invalid sema.toml key at line {line_number}: {raw:?}"
            ));
        }
        if component.len() > CONFIG_MAX_STRING_BYTES {
            return Err(format!(
                "sema.toml key exceeds maximum {CONFIG_MAX_STRING_BYTES} bytes"
            ));
        }
        path.push(component.to_string());
    }
    Ok(path)
}

fn register_table(
    path: &[String],
    explicit: bool,
    line_number: usize,
    flat: &BTreeMap<String, Scalar>,
    tables: &mut BTreeSet<String>,
    explicit_tables: &mut BTreeSet<String>,
) -> Result<(), String> {
    for end in 1..=path.len() {
        let table = path[..end].join(".");
        if flat.contains_key(&table) {
            return Err(format!(
                "invalid sema.toml line {line_number}: '{table}' is already a value"
            ));
        }
        tables.insert(table);
    }
    if explicit {
        let table = path.join(".");
        if !explicit_tables.insert(table.clone()) {
            return Err(format!(
                "duplicate table '[{table}]' in sema.toml at line {line_number}"
            ));
        }
    }
    Ok(())
}

fn register_parent_tables(
    path: &[String],
    line_number: usize,
    flat: &BTreeMap<String, Scalar>,
    tables: &mut BTreeSet<String>,
) -> Result<(), String> {
    for end in 1..path.len() {
        let table = path[..end].join(".");
        if flat.contains_key(&table) {
            return Err(format!(
                "invalid sema.toml line {line_number}: '{table}' is already a value"
            ));
        }
        tables.insert(table);
    }
    Ok(())
}

fn split_assignment(line: &str, line_number: usize) -> Result<(&str, &str), String> {
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        match quote {
            Some('"') if escaped => escaped = false,
            Some('"') if character == '\\' => escaped = true,
            Some(active) if character == active => quote = None,
            Some(_) => {}
            None if matches!(character, '"' | '\'') => quote = Some(character),
            None if character == '=' => {
                let key = line[..index].trim();
                let value = line[index + 1..].trim();
                if key.is_empty() || value.is_empty() {
                    break;
                }
                return Ok((key, value));
            }
            None => {}
        }
    }
    Err(format!(
        "invalid sema.toml line {line_number}: expected key = value"
    ))
}

fn parse_scalar(raw: &str, key: &str, line_number: usize) -> Result<Scalar, String> {
    let scalar = if raw.starts_with('"') {
        Scalar::String(parse_basic_string(raw, line_number)?)
    } else if raw.starts_with('\'') {
        Scalar::String(parse_literal_string(raw, line_number)?)
    } else if raw == "true" || raw == "false" {
        Scalar::Boolean(raw == "true")
    } else if valid_integer(raw) {
        let normalized = raw.replace('_', "");
        let value = normalized
            .parse::<i64>()
            .map_err(|_| format!("invalid sema.toml integer at line {line_number}: {raw:?}"))?;
        Scalar::Integer(value, raw.to_string())
    } else if valid_float(raw) {
        let normalized = raw.replace('_', "");
        let value = match normalized.as_str() {
            "inf" | "+inf" => f64::INFINITY,
            "-inf" => f64::NEG_INFINITY,
            "nan" | "+nan" => f64::NAN,
            "-nan" => -f64::NAN,
            _ => normalized
                .parse::<f64>()
                .map_err(|_| format!("invalid sema.toml float at line {line_number}: {raw:?}"))?,
        };
        Scalar::Float(value, raw.to_string())
    } else {
        return Err(format!(
            "invalid or unsupported sema.toml value for '{key}' at line {line_number}: {raw:?}"
        ));
    };
    if matches!(&scalar, Scalar::String(value) if value.len() > CONFIG_MAX_STRING_BYTES) {
        return Err(format!(
            "sema.toml string '{key}' exceeds maximum {CONFIG_MAX_STRING_BYTES} bytes"
        ));
    }
    Ok(scalar)
}

fn parse_basic_string(raw: &str, line_number: usize) -> Result<String, String> {
    let mut chars = raw.chars();
    let opening = chars.next();
    debug_assert_eq!(opening, Some('"'));
    let mut out = String::new();
    while let Some(character) = chars.next() {
        match character {
            '"' if chars.next().is_none() => return Ok(out),
            '"' => break,
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| format!("invalid sema.toml escape at line {line_number}"))?;
                match escaped {
                    '"' | '\\' => out.push(escaped),
                    'b' => out.push('\u{0008}'),
                    't' => out.push('\t'),
                    'n' => out.push('\n'),
                    'f' => out.push('\u{000c}'),
                    'r' => out.push('\r'),
                    'u' => out.push(read_unicode_escape(&mut chars, 4, line_number)?),
                    'U' => out.push(read_unicode_escape(&mut chars, 8, line_number)?),
                    _ => {
                        return Err(format!(
                            "invalid sema.toml escape at line {line_number}: \\{escaped}"
                        ));
                    }
                }
            }
            control if control <= '\u{001f}' => {
                return Err(format!(
                    "invalid control character in sema.toml string at line {line_number}"
                ));
            }
            other => out.push(other),
        }
        if out.len() > CONFIG_MAX_STRING_BYTES {
            return Ok(out);
        }
    }
    Err(format!(
        "invalid sema.toml string at line {line_number}: trailing content"
    ))
}

fn parse_literal_string(raw: &str, line_number: usize) -> Result<String, String> {
    let mut chars = raw.chars();
    let opening = chars.next();
    debug_assert_eq!(opening, Some('\''));
    let mut out = String::new();
    while let Some(character) = chars.next() {
        match character {
            '\'' if chars.next().is_none() => return Ok(out),
            '\'' => break,
            control if control <= '\u{001f}' => {
                return Err(format!(
                    "invalid control character in sema.toml string at line {line_number}"
                ));
            }
            other => out.push(other),
        }
        if out.len() > CONFIG_MAX_STRING_BYTES {
            return Ok(out);
        }
    }
    Err(format!(
        "invalid sema.toml string at line {line_number}: trailing content"
    ))
}

fn read_unicode_escape(
    chars: &mut std::str::Chars<'_>,
    digits: usize,
    line_number: usize,
) -> Result<char, String> {
    let mut codepoint = 0;
    for _ in 0..digits {
        let digit = chars
            .next()
            .and_then(|character| character.to_digit(16))
            .ok_or_else(|| format!("invalid Unicode escape in sema.toml at line {line_number}"))?;
        codepoint = codepoint * 16 + digit;
    }
    char::from_u32(codepoint)
        .ok_or_else(|| format!("invalid Unicode scalar in sema.toml at line {line_number}"))
}

fn valid_integer(raw: &str) -> bool {
    let digits = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    valid_digits(digits)
        && (digits == "0" || !digits.starts_with('0'))
        && !raw.contains(['.', 'e', 'E'])
}

fn valid_float(raw: &str) -> bool {
    let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    if matches!(unsigned, "inf" | "nan") {
        return true;
    }
    let mut exponent = unsigned.split(['e', 'E']);
    let mantissa = exponent.next().unwrap_or("");
    let exponent_digits = exponent.next();
    if exponent.next().is_some() {
        return false;
    }
    if let Some(exponent_digits) = exponent_digits {
        let exponent_digits = exponent_digits
            .strip_prefix(['+', '-'])
            .unwrap_or(exponent_digits);
        if !valid_digits(exponent_digits) {
            return false;
        }
    }
    let mut decimal = mantissa.split('.');
    let integer = decimal.next().unwrap_or("");
    let fraction = decimal.next();
    if decimal.next().is_some() || !valid_digits(integer) {
        return false;
    }
    match fraction {
        Some(fraction) => valid_digits(fraction),
        None => exponent_digits.is_some(),
    }
}

fn valid_digits(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.first().is_some_and(u8::is_ascii_digit)
        && bytes.last().is_some_and(u8::is_ascii_digit)
        && bytes.iter().enumerate().all(|(index, byte)| {
            byte.is_ascii_digit()
                || (*byte == b'_'
                    && bytes[index - 1].is_ascii_digit()
                    && bytes[index + 1].is_ascii_digit())
        })
}

fn is_security_setting(key: &str, namespace: &str) -> bool {
    key == namespace || key.starts_with(&format!("{namespace}."))
}

fn string_value<'a>(key: &str, value: &'a Scalar) -> Result<&'a str, String> {
    match value {
        Scalar::String(value) => Ok(value),
        _ => Err(format!(
            "sema.toml setting '{key}' must be a string, got {}",
            value.kind()
        )),
    }
}

fn non_negative_integer(key: &str, value: &Scalar) -> Result<i64, String> {
    match value {
        Scalar::Integer(value, _) if *value >= 0 => Ok(*value),
        _ => Err(format!(
            "sema.toml setting '{key}' must be a non-negative integer"
        )),
    }
}

fn positive_integer(key: &str, value: &Scalar) -> Result<i64, String> {
    match value {
        Scalar::Integer(value, _) if *value > 0 => Ok(*value),
        _ => Err(format!(
            "sema.toml setting '{key}' must be a positive integer"
        )),
    }
}

fn positive_size(key: &str, value: &Scalar) -> Result<usize, String> {
    let value = positive_integer(key, value)?;
    usize::try_from(value).map_err(|_| format!("sema.toml setting '{key}' exceeds usize"))
}

fn finite_number(key: &str, value: &Scalar) -> Result<f64, String> {
    let value = match value {
        Scalar::Integer(value, _) => *value as f64,
        Scalar::Float(value, _) => *value,
        _ => {
            return Err(format!(
                "sema.toml setting '{key}' must be a number, got {}",
                value.kind()
            ));
        }
    };
    if !value.is_finite() {
        return Err(format!("sema.toml setting '{key}' must be finite"));
    }
    Ok(value)
}

fn boolean(key: &str, value: &Scalar) -> Result<bool, String> {
    match value {
        Scalar::Boolean(value) => Ok(*value),
        _ => Err(format!(
            "sema.toml setting '{key}' must be a boolean, got {}",
            value.kind()
        )),
    }
}

fn journal_level(key: &str, value: &Scalar) -> Result<JournalLevel, String> {
    let value = string_value(key, value)?;
    match value.trim().to_ascii_lowercase().as_str() {
        "off" | "none" | "minimal" | "min" | "standard" | "audit" | "compliance" | "full" => {
            Ok(JournalLevel::parse(value))
        }
        _ => Err(format!(
            "invalid sema.toml journal.level {value:?}; expected off|minimal|standard|audit"
        )),
    }
}

fn heal_apply(key: &str, value: &Scalar) -> Result<HealApply, String> {
    let value = string_value(key, value)?;
    match value.trim().to_ascii_lowercase().as_str() {
        "staged" | "live" | "inprocess" | "in-process" | "ephemeral" | "persistent" | "persist"
        | "durable" => Ok(HealApply::parse(value)),
        _ => Err(format!(
            "invalid sema.toml heal.apply {value:?}; expected staged|live|persistent"
        )),
    }
}
