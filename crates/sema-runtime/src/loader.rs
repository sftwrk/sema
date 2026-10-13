//! Project loader + program entry. Eagerly loads project `src/*.sema`, follows
//! installed-package imports transitively, registers the reachable declarations
//! into one `Interp`, wires module scopes, runs top-level statements, then calls
//! `main()` in `main.sema`.
//!
//! Project modules use relative physical identities; a unique file stem remains
//! a compatibility import alias. Installed modules use package-qualified
//! physical identities with the same unique-stem compatibility rule.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::parser;

use crate::debug_snapshot::{PatchMode, SnapshotModule, SourceOrigin, SourceSnapshotRequest};
use crate::effects::is_effect_path;
use crate::engine::DeterministicEngine;
use crate::env::Env;
use crate::errors::Flow;
use crate::interp::*;
use crate::journal::{Journal, JournalLevel, RunContext};
use crate::value::*;

#[derive(Clone, Copy)]
enum SourceCapture {
    /// Never capture: child sessions, assurance mutants, and every in-memory
    /// `build_from_modules` tool path.
    Disabled,
    /// Capture only on the explicit opt-in: `[journal] source_capture = true`
    /// or `SEMA_DEBUG_SOURCE=1`. There is no implicit debugger capture.
    Configured,
}

/// Called once with the freshly published run directory, before module
/// top-level statements execute — the seam `sema debug run` uses to bring a
/// live loopback inspector up for the whole observable program.
pub(crate) type PublishHook = Box<dyn FnOnce(&Path) -> Result<(), String>>;

pub struct RunOutcome {
    pub project: String,
    #[cfg(not(feature = "no-journal"))]
    pub journal_path: PathBuf,
    pub main_result: Value,
    pub execution_coverage: crate::bytecode::ExecutionCoverage,
}

impl RunOutcome {
    pub fn journal_path(&self) -> Option<&Path> {
        #[cfg(not(feature = "no-journal"))]
        {
            Some(&self.journal_path)
        }
        #[cfg(feature = "no-journal")]
        {
            None
        }
    }
}
fn record_execution_coverage(interp: &mut Interp) -> crate::bytecode::ExecutionCoverage {
    let coverage = interp.execution_counters.snapshot(interp.use_vm);
    interp.journal.decision(
        "execution.coverage",
        &[
            ("vm_requested", coverage.vm_requested.to_string()),
            ("bytecode_calls", coverage.bytecode_calls.to_string()),
            ("tree_walker_calls", coverage.tree_walker_calls.to_string()),
            ("model_calls", coverage.model_calls.to_string()),
            ("foreign_calls", coverage.foreign_calls.to_string()),
            (
                "interpreter_only_constructs",
                coverage.interpreter_only_constructs(),
            ),
        ],
    );
    coverage
}

/// Load and run a project directory, executing `main()`.
pub fn run_project(root: &Path) -> Result<RunOutcome, String> {
    run_loaded_project(Interp::load(root)?)
}

/// Load and run a project with arguments declared by its native `args` suite.
pub fn run_project_with_args(root: &Path, args: &[String]) -> Result<RunOutcome, String> {
    run_loaded_project(Interp::load_with_program_args(root, args)?)
}

/// A loaded project kept alive for repeated calls — the embedding API used by
/// the in-process language bridges (INTEROP.md §4/§5). Loading runs module-level
/// statements once (so a top-level index/model is built a single time), then
/// `call` invokes exported functions across many host calls.
pub struct Session {
    interp: Interp,
    calls: u64,
    failed: bool,
    closed: bool,
}

#[derive(Debug)]
pub struct SessionCall {
    pub value_json: String,
    pub model_calls: i64,
    pub total_tokens: i64,
    /// Agent invocations that executed in the isolated session.
    pub agent_calls: u64,
}

/// Usage survives every launched worker outcome, including typed failures.
#[derive(Debug)]
pub(crate) struct SessionOutcome {
    pub result: Result<String, (String, SessionCause)>,
    pub model_calls: i64,
    pub total_tokens: i64,
    pub agent_calls: u64,
}

/// A typed cause either has faithful wire encoding or an explicit transport
/// failure. The full diagnostic is carried separately and never re-encoded.
#[derive(Debug)]
pub(crate) enum SessionCause {
    Encoded(String),
    EncodingFailure(String),
}

impl SessionCause {
    pub(crate) fn from_value(value: &Value) -> Self {
        match crate::json::try_to_durable_json(value) {
            Ok(encoded) => Self::Encoded(encoded),
            Err(reason) => Self::EncodingFailure(reason.to_string()),
        }
    }

    pub(crate) fn into_value(self) -> Value {
        let reason = match self {
            Self::Encoded(encoded) => match crate::json::parse_durable(&encoded) {
                Ok(value) => return value,
                Err(reason) => reason,
            },
            Self::EncodingFailure(reason) => reason,
        };
        // Error payloads remain bounded even if an encoder/parser diagnostic
        // itself contains user-controlled text.
        let detail: String = reason.chars().take(1024).collect();
        Value::error(
            "TransportError",
            format!("typed error cause could not be transported: {detail}"),
        )
    }
}

impl Session {
    pub fn load(root: &Path) -> Result<Session, String> {
        Ok(Session {
            interp: Interp::load(root)?,
            calls: 0,
            failed: false,
            closed: false,
        })
    }

    /// `parent_observation` is the parent's typed observation identity for
    /// this child — `(circuit_id, member node id)` — when the parent declared
    /// the member node before spawning. It is threaded into the child's run
    /// manifest and stamped on every observation event the child journals,
    /// so consumers can join the two streams by identity alone.
    pub(crate) fn load_child(
        root: &Path,
        parent_run_id: &str,
        track_id: &str,
        parent_observation: Option<(String, String)>,
    ) -> Result<Session, String> {
        let context = match &parent_observation {
            Some((circuit_id, node_id)) => {
                RunContext::child_observed(parent_run_id, track_id, circuit_id, node_id)
            }
            None => RunContext::child(parent_run_id, track_id),
        };
        Ok(Session {
            interp: Interp::load_with_run_context(root, context)?,
            calls: 0,
            failed: false,
            closed: false,
        })
    }

    pub fn close(mut self) -> Result<(), String> {
        let outcome = if self.failed {
            "error"
        } else if self.calls == 0 {
            "session.unused"
        } else {
            "ok"
        };
        record_execution_coverage(&mut self.interp);
        self.closed = true;
        self.interp.journal.finish(outcome)
    }

    /// Call an exported Sema function `module.func(arg)` where `arg` and the
    /// return value are strings (JSON is carried as a string across the
    /// boundary, so no internal value types are exposed to the host language).
    pub fn call_str(&mut self, module: &str, func: &str, arg: &str) -> Result<String, String> {
        self.calls += 1;
        let Some(env) = self.interp.module_envs.get(module).cloned() else {
            self.failed = true;
            return Err(format!("no module '{module}'"));
        };
        let Some(f) = env.get(func) else {
            self.failed = true;
            return Err(format!("no function '{func}' in module '{module}'"));
        };
        let ctx = self.interp.ctx(module);
        let result = self.interp.call_value(
            &ctx,
            &f,
            vec![Value::str(arg)],
            Vec::new(),
            sema_core::span::Span::dummy(),
        );
        if let Err(error) = self.interp.journal.check() {
            self.failed = true;
            return Err(error);
        }
        match result {
            Ok(Value::Str(value)) => Ok((*value).clone()),
            Ok(value) => {
                self.failed = true;
                Err(format!(
                    "isolated string call returned {}, expected str",
                    value.type_name()
                ))
            }
            Err(Flow::Error(e)) => {
                self.failed = true;
                Err(format!("{}: {}", e.kind(), e.message()))
            }
            Err(_) => {
                self.failed = true;
                Err("isolated call terminated with non-local control flow".to_string())
            }
        }
    }

    /// Serialized context-packet call used by isolated circuit workers. The
    /// child owns its interpreter session; only JSON and usage counters cross
    /// the thread boundary.
    pub fn call_json(
        &mut self,
        module: &str,
        func: &str,
        input_json: &str,
    ) -> Result<SessionCall, String> {
        let input = crate::json::parse(input_json)?;
        let outcome = self.call_value_within(
            module,
            func,
            input,
            crate::budget::BudgetSpec::default(),
            false,
        );
        outcome
            .result
            .map(|value_json| SessionCall {
                value_json,
                model_calls: outcome.model_calls,
                total_tokens: outcome.total_tokens,
                agent_calls: outcome.agent_calls,
            })
            .map_err(|(message, _)| message)
    }

    /// Faithful internal worker transport; counters are independent of outcome.
    pub(crate) fn call_json_within(
        &mut self,
        module: &str,
        func: &str,
        input_json: &str,
        share: crate::budget::BudgetSpec,
    ) -> SessionOutcome {
        match crate::json::parse_durable(input_json) {
            Ok(input) => self.call_value_within(module, func, input, share, true),
            Err(message) => {
                self.failed = true;
                SessionOutcome {
                    result: Err((
                        message.clone(),
                        SessionCause::from_value(&Value::error("TransportError", message)),
                    )),
                    model_calls: 0,
                    total_tokens: 0,
                    agent_calls: 0,
                }
            }
        }
    }

    fn call_value_within(
        &mut self,
        module: &str,
        func: &str,
        mut input: Value,
        share: crate::budget::BudgetSpec,
        durable: bool,
    ) -> SessionOutcome {
        self.calls += 1;
        self.interp
            .push_budget(share, "parallel member share".to_string(), None);
        let result = (|| {
            let env = self
                .interp
                .module_envs
                .get(module)
                .cloned()
                .ok_or_else(|| {
                    Flow::Error(crate::errors::RtError::new(
                        "NameError",
                        format!("no module '{module}'"),
                    ))
                })?;
            let callable = env.get(func).ok_or_else(|| {
                Flow::Error(crate::errors::RtError::new(
                    "NameError",
                    format!("no function '{func}' in module '{module}'"),
                ))
            })?;
            let param_type = match &callable {
                Value::Agent(agent) => agent
                    .decl
                    .callable
                    .params
                    .first()
                    .and_then(|p| p.ty.as_ref()),
                Value::Fn(function) => function.def.params.first().and_then(|p| p.ty.as_ref()),
                _ => None,
            };
            if let Some(ty) = param_type {
                input = self.interp.coerce_to_type(input, ty).map_err(|message| {
                    Flow::Error(crate::errors::RtError::new(
                        "TypeError",
                        format!("input type error: {message}"),
                    ))
                })?;
            }
            let ctx = self.interp.ctx(module);
            self.interp.call_value(
                &ctx,
                &callable,
                vec![input],
                Vec::new(),
                sema_core::span::Span::dummy(),
            )
        })();
        let spend = self
            .interp
            .budget_stack
            .pop()
            .map(|frame| frame.spend.clone())
            .unwrap_or_default();
        let agent_calls = spend.agent_calls.get();
        let model_calls = spend.model_calls.get() as i64;
        let total_tokens = spend.tokens.get() as i64;
        let result = match self.interp.journal.check() {
            Ok(()) => result,
            Err(message) => Err(Flow::Error(crate::errors::RtError::new(
                "JournalUnavailable",
                message,
            ))),
        };
        let result = match result {
            Ok(value) => {
                let encoded = if durable {
                    crate::json::try_to_durable_json(&value)
                } else {
                    crate::json::try_to_json(&value)
                };
                encoded.map_err(|error| {
                    if durable {
                        crate::errors::RtError::new(
                            "TransportError",
                            format!("output encoding failed: {error}"),
                        )
                    } else {
                        crate::errors::RtError::new(
                            "JsonError",
                            format!("output JSON encoding failed: {error}"),
                        )
                    }
                })
            }
            Err(Flow::Error(error)) => Err(error),
            Err(_) => Err(crate::errors::RtError::new(
                "ControlFlowError",
                "isolated call terminated with non-local control flow",
            )),
        }
        .map_err(|error| {
            self.failed = true;
            let message = format!("{}: {}", error.kind(), error.message());
            let cause = SessionCause::from_value(&error.value);
            (message, cause)
        });
        SessionOutcome {
            result,
            model_calls,
            total_tokens,
            agent_calls,
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.closed {
            return;
        }
        let outcome = if self.failed {
            "error"
        } else if self.calls == 0 {
            "session.unused"
        } else {
            "ok"
        };
        record_execution_coverage(&mut self.interp);
        if let Err(error) = self.interp.journal.finish(outcome) {
            eprintln!("[sema] session journal finalization failed: {error}");
        }
    }
}

/// Run a project with the bytecode VM explicitly on or off (bypassing the
/// `SEMA_VM` env var) — used by parity tests to prove both paths agree.
pub fn run_project_vm(root: &Path, use_vm: bool) -> Result<RunOutcome, String> {
    let mut interp = Interp::load(root)?;
    interp.use_vm = use_vm;
    run_loaded_project(interp)
}

/// Run a project with both explicit VM selection and native program arguments.
pub fn run_project_vm_with_args(
    root: &Path,
    use_vm: bool,
    args: &[String],
) -> Result<RunOutcome, String> {
    let mut interp = Interp::load_with_program_args(root, args)?;
    interp.use_vm = use_vm;
    run_loaded_project(interp)
}

pub(crate) fn run_loaded_project(mut interp: Interp) -> Result<RunOutcome, String> {
    let project_source_root = fs::canonicalize(interp.root.join("src"))
        .map_err(|error| format!("cannot resolve project source root: {error}"))?;
    let is_project_module = |name: &str| {
        interp
            .source_paths
            .get(name)
            .is_some_and(|path| path.starts_with(&project_source_root))
    };
    let main_module = if is_project_module("main") {
        "main".to_string()
    } else {
        let candidates = interp
            .module_envs
            .keys()
            .filter(|name| {
                name.rsplit('.').next() == Some("main") && is_project_module(name.as_str())
            })
            .cloned()
            .collect::<Vec<_>>();
        match candidates.as_slice() {
            [module] => module.clone(),
            [] => return Err("no main.sema module found in the project".to_string()),
            _ => {
                return Err(format!(
                    "multiple nested main.sema modules found: {}; add src/main.sema or keep one nested entrypoint",
                    candidates.join(", ")
                ));
            }
        }
    };
    let main_env = interp
        .module_envs
        .get(&main_module)
        .cloned()
        .ok_or_else(|| format!("no {main_module} module found in the project"))?;
    let main_fn = main_env
        .get("main")
        .ok_or_else(|| format!("no main() function found in {main_module}.sema"))?;
    let ctx = interp.ctx(&main_module);
    let result = match interp.call_value(
        &ctx,
        &main_fn,
        Vec::new(),
        Vec::new(),
        sema_core::span::Span::dummy(),
    ) {
        Ok(v) => v,
        Err(Flow::Error(e)) => {
            if e.kind() == "ArgParseHelp" {
                interp.journal.finish("help")?;
                return Err(format!("ArgParseHelp: {}", e.message()));
            }
            // An uncaught error emits the reflected repair packet (§5.48) — the
            // same trace a program gets from the `trace` keyword — to stderr, so
            // both a human and an LLM have interfaces + docs + frames to self-fix.
            interp.capture_error(&e);
            record_execution_coverage(&mut interp);
            interp.journal.finish(&format!("error: {}", e.kind()))?;
            if let Value::Struct(t) = interp.build_trace() {
                if let Some(Value::Str(md)) = t.fields.borrow().get("markdown") {
                    eprintln!("\n[sema] uncaught error — self-repair packet:\n\n{md}");
                }
            }
            return Err(format!(
                "{}: {}{}",
                e.kind(),
                e.message(),
                if e.trace.is_empty() {
                    String::new()
                } else {
                    format!("  (in {})", e.trace.join(" -> "))
                }
            ));
        }
        Err(_) => Value::None,
    };
    // Flush collector buffers to `.sema/collectors/` (§5.16), then close the
    // period of use (EU AI Act Art. 12 — start/end of each use).
    interp.flush_collectors();
    let execution_coverage = record_execution_coverage(&mut interp);
    interp.journal.finish("ok")?;
    Ok(RunOutcome {
        project: interp.pkg.clone(),
        #[cfg(not(feature = "no-journal"))]
        journal_path: interp
            .journal
            .path()
            .expect("journal path is present when journaling is compiled in")
            .to_path_buf(),
        main_result: result,
        execution_coverage,
    })
}

/// Hard loader ceilings. A load applies them across project + installed-package
/// sources; check/assure applies them across project + test sources.
pub const LOADER_MAX_DIRECTORY_DEPTH: usize = 32;
pub const LOADER_MAX_DIRECTORIES: usize = 2_048;
pub const LOADER_MAX_ENTRIES: usize = 16_384;
pub const LOADER_MAX_PATH_BYTES: usize = 2 * 1024 * 1024;
pub const LOADER_MAX_PACKAGES: usize = 256;
pub const LOADER_MAX_MODULES: usize = 1_024;
pub const LOADER_MAX_SOURCE_BYTES: u64 = 1_048_576;
pub const LOADER_MAX_AGGREGATE_SOURCE_BYTES: u64 = 8_388_608;

#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(windows)]
type FileIdentity = (u64, u64);
#[cfg(not(any(unix, windows)))]
type FileIdentity = PathBuf;

#[cfg(unix)]
fn file_identity(_path: &Path, metadata: &Metadata) -> Result<FileIdentity, String> {
    use std::os::unix::fs::MetadataExt;

    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path, metadata: &Metadata) -> Result<FileIdentity, String> {
    use std::os::windows::fs::MetadataExt;

    let volume = metadata
        .volume_serial_number()
        .ok_or_else(|| format!("cannot identify filesystem volume for {}", path.display()))?;
    let index = metadata
        .file_index()
        .ok_or_else(|| format!("cannot identify filesystem entry {}", path.display()))?;
    Ok((u64::from(volume), index))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(path: &Path, _metadata: &Metadata) -> Result<FileIdentity, String> {
    fs::canonicalize(path).map_err(|error| format!("cannot identify {}: {error}", path.display()))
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

#[derive(Clone)]
struct DiscoveredSource {
    module_id: String,
    short_import: Option<String>,
    path: PathBuf,
    source_root: PathBuf,
    bytes: u64,
    identity: FileIdentity,
}

#[derive(Default)]
struct Discovery {
    visited: BTreeMap<FileIdentity, PathBuf>,
    directory_count: usize,
    entry_count: usize,
    path_bytes: usize,
    module_count: usize,
    aggregate_bytes: u64,
}

fn excluded_source_directory(name: &std::ffi::OsStr) -> bool {
    matches!(
        name.to_str(),
        Some(".git" | ".venv" | "node_modules" | "__pycache__" | ".cache")
    )
}

impl Discovery {
    fn record_directory(&mut self, path: &Path) -> Result<(), String> {
        self.directory_count += 1;
        if self.directory_count > LOADER_MAX_DIRECTORIES {
            return Err(format!(
                "source tree exceeds maximum {LOADER_MAX_DIRECTORIES} directories at {}",
                path.display()
            ));
        }
        Ok(())
    }

    fn record_entry(&mut self, path: &Path) -> Result<(), String> {
        self.entry_count += 1;
        if self.entry_count > LOADER_MAX_ENTRIES {
            return Err(format!(
                "source tree exceeds maximum {LOADER_MAX_ENTRIES} filesystem entries"
            ));
        }
        self.path_bytes = self
            .path_bytes
            .checked_add(path.to_string_lossy().len())
            .ok_or_else(|| "source path byte count overflow".to_string())?;
        if self.path_bytes > LOADER_MAX_PATH_BYTES {
            return Err(format!(
                "source tree exceeds maximum {LOADER_MAX_PATH_BYTES} aggregate path bytes"
            ));
        }
        Ok(())
    }

    fn record_identity(
        &mut self,
        path: &Path,
        metadata: &Metadata,
    ) -> Result<FileIdentity, String> {
        let identity = file_identity(path, metadata)?;
        if let Some(previous) = self.visited.insert(identity.clone(), path.to_path_buf()) {
            return Err(format!(
                "filesystem identity visited twice: {} and {}",
                previous.display(),
                path.display()
            ));
        }
        Ok(identity)
    }

    fn collect(
        &mut self,
        dir: &Path,
        source_root: &Path,
        package: Option<&str>,
        depth: usize,
        out: &mut Vec<DiscoveredSource>,
    ) -> Result<(), String> {
        if depth > LOADER_MAX_DIRECTORY_DEPTH {
            return Err(format!(
                "source tree exceeds maximum directory depth {LOADER_MAX_DIRECTORY_DEPTH}: {}",
                dir.display()
            ));
        }
        self.record_directory(dir)?;
        let metadata = safe_metadata(dir)?;
        if is_link(&metadata) {
            return Err(format!(
                "source tree symlink is forbidden: {}",
                dir.display()
            ));
        }
        if !metadata.is_dir() {
            return Err(format!(
                "source directory is not a directory: {}",
                dir.display()
            ));
        }
        let dir = canonical_within(dir, source_root, "source directory")?;
        self.record_identity(&dir, &metadata)?;

        let mut entries = Vec::new();
        for entry in fs::read_dir(&dir)
            .map_err(|error| format!("cannot read directory {}: {error}", dir.display()))?
        {
            let path = entry
                .map_err(|error| format!("cannot read entry in {}: {error}", dir.display()))?
                .path();
            self.record_entry(&path)?;
            entries.push(path);
        }
        entries.sort();

        for path in entries {
            let metadata = safe_metadata(&path)?;
            if is_link(&metadata) {
                return Err(format!(
                    "source tree symlink is forbidden: {}",
                    path.display()
                ));
            }
            if metadata.is_dir() {
                if path.file_name().is_some_and(excluded_source_directory) {
                    continue;
                }
                if path.join("sema.toml").is_file() {
                    continue;
                }
                self.collect(&path, source_root, package, depth + 1, out)?;
                // A nested manifest starts a different package namespace.
                // The workspace catalog discovers it independently.
                continue;
            }
            if !metadata.is_file() {
                return Err(format!(
                    "source tree entry is not a regular file: {}",
                    path.display()
                ));
            }
            if path.extension().is_none_or(|extension| extension != "sema") {
                continue;
            }
            if metadata.len() > LOADER_MAX_SOURCE_BYTES {
                return Err(format!(
                    "source exceeds maximum {LOADER_MAX_SOURCE_BYTES} bytes: {} ({} bytes)",
                    path.display(),
                    metadata.len()
                ));
            }
            if self.module_count == LOADER_MAX_MODULES {
                return Err(format!(
                    "project exceeds maximum {LOADER_MAX_MODULES} Sema modules"
                ));
            }
            let aggregate_bytes = self
                .aggregate_bytes
                .checked_add(metadata.len())
                .ok_or_else(|| "aggregate source byte count overflow".to_string())?;
            if aggregate_bytes > LOADER_MAX_AGGREGATE_SOURCE_BYTES {
                return Err(format!(
                    "project exceeds maximum {LOADER_MAX_AGGREGATE_SOURCE_BYTES} aggregate source bytes"
                ));
            }
            let canonical = canonical_within(&path, source_root, "source file")?;
            let identity = self.record_identity(&canonical, &metadata)?;
            let stem = canonical
                .file_stem()
                .ok_or_else(|| format!("source has no file stem: {}", canonical.display()))?
                .to_str()
                .ok_or_else(|| {
                    format!(
                        "source file stem is not valid UTF-8: {}",
                        canonical.display()
                    )
                })?
                .to_string();
            let relative = canonical.strip_prefix(source_root).map_err(|_| {
                format!("source is outside its source root: {}", canonical.display())
            })?;
            let mut segments = Vec::new();
            for component in relative.parent().into_iter().flat_map(Path::components) {
                let segment = component.as_os_str().to_str().ok_or_else(|| {
                    format!("module path is not valid UTF-8: {}", canonical.display())
                })?;
                segments.push(segment.to_string());
            }
            segments.push(stem.clone());
            let physical_module = segments.join(".");
            let (module_id, short_import) = if let Some(package) = package {
                (
                    format!("{package}.{physical_module}"),
                    Some(format!("{package}.{stem}")),
                )
            } else {
                (physical_module, None)
            };
            self.module_count += 1;
            self.aggregate_bytes = aggregate_bytes;
            out.push(DiscoveredSource {
                module_id,
                short_import,
                path: canonical,
                source_root: source_root.to_path_buf(),
                bytes: metadata.len(),
                identity,
            });
        }
        Ok(())
    }
}

fn safe_metadata(path: &Path) -> Result<Metadata, String> {
    fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {}: {error}", path.display()))
}

fn canonical_within(path: &Path, boundary: &Path, kind: &str) -> Result<PathBuf, String> {
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("cannot canonicalize {}: {error}", path.display()))?;
    if !canonical.starts_with(boundary) {
        return Err(format!(
            "{kind} escapes its intended root: {} is outside {}",
            canonical.display(),
            boundary.display()
        ));
    }
    Ok(canonical)
}

pub(crate) fn canonical_project_root(root: &Path) -> Result<PathBuf, String> {
    let metadata = safe_metadata(root)?;
    if is_link(&metadata) {
        return Err(format!(
            "project root symlink is forbidden: {}",
            root.display()
        ));
    }
    if !metadata.is_dir() {
        return Err(format!(
            "project root is not a directory: {}",
            root.display()
        ));
    }
    fs::canonicalize(root).map_err(|error| {
        format!(
            "cannot canonicalize project root {}: {error}",
            root.display()
        )
    })
}

fn optional_directory(path: &Path, boundary: &Path, kind: &str) -> Result<Option<PathBuf>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot inspect {}: {error}", path.display())),
    };
    if is_link(&metadata) {
        return Err(format!("{kind} symlink is forbidden: {}", path.display()));
    }
    if !metadata.is_dir() {
        return Err(format!("{kind} is not a directory: {}", path.display()));
    }
    canonical_within(path, boundary, kind).map(Some)
}

fn sort_sources(files: &mut [DiscoveredSource]) {
    files
        .sort_by(|left, right| (&left.module_id, &left.path).cmp(&(&right.module_id, &right.path)));
}

fn reject_duplicate_project_modules(
    files: &[DiscoveredSource],
    include_tests: bool,
) -> Result<(), String> {
    let mut seen = BTreeMap::new();
    for source in files {
        if let Some(previous) = seen.insert(source.module_id.clone(), source.path.clone()) {
            return Err(format!(
                "duplicate module '{}': {} and {} — physical module ids are relative to src/{}",
                source.module_id,
                previous.display(),
                source.path.display(),
                if include_tests { " or tests/" } else { "" }
            ));
        }
    }
    Ok(())
}

fn discover_project_sources(
    root: &Path,
    include_tests: bool,
) -> Result<(PathBuf, Discovery, Vec<DiscoveredSource>), String> {
    let project_root = canonical_project_root(root)?;
    let mut discovery = Discovery::default();
    discovery.record_identity(&project_root, &safe_metadata(&project_root)?)?;
    let src_dir = optional_directory(&root.join("src"), &project_root, "project source root")?
        .ok_or_else(|| {
            format!(
                "project source root does not exist: {}",
                root.join("src").display()
            )
        })?;
    let mut files = Vec::new();
    discovery.collect(&src_dir, &src_dir, None, 0, &mut files)?;
    if include_tests {
        if let Some(tests_dir) =
            optional_directory(&root.join("tests"), &project_root, "project tests root")?
        {
            discovery.collect(&tests_dir, &tests_dir, None, 0, &mut files)?;
        }
    }
    sort_sources(&mut files);
    reject_duplicate_project_modules(&files, include_tests)?;
    Ok((project_root, discovery, files))
}

fn discover_installed_sources(
    root: &Path,
    project_root: &Path,
    discovery: &mut Discovery,
    out: &mut Vec<DiscoveredSource>,
) -> Result<(), String> {
    let Some(sema_dir) = optional_directory(&root.join(".sema"), project_root, ".sema root")?
    else {
        return Ok(());
    };
    discovery.record_identity(&sema_dir, &safe_metadata(&sema_dir)?)?;
    let Some(packages_dir) = optional_directory(
        &sema_dir.join("packages"),
        &sema_dir,
        "installed-package root",
    )?
    else {
        return Ok(());
    };
    discovery.record_identity(&packages_dir, &safe_metadata(&packages_dir)?)?;

    let mut packages = Vec::new();
    for entry in fs::read_dir(&packages_dir)
        .map_err(|error| format!("cannot read directory {}: {error}", packages_dir.display()))?
    {
        let path = entry
            .map_err(|error| format!("cannot read entry in {}: {error}", packages_dir.display()))?
            .path();
        discovery.record_entry(&path)?;
        packages.push(path);
    }
    packages.sort();

    if packages.len() > LOADER_MAX_PACKAGES {
        return Err(format!(
            "installed package store exceeds maximum {LOADER_MAX_PACKAGES} packages"
        ));
    }

    for package in packages {
        let metadata = safe_metadata(&package)?;
        if is_link(&metadata) {
            return Err(format!(
                "installed-package symlink is forbidden: {}",
                package.display()
            ));
        }
        if metadata.is_file() {
            continue;
        }
        if !metadata.is_dir() {
            return Err(format!(
                "installed-package entry is not a regular file or directory: {}",
                package.display()
            ));
        }
        let package = canonical_within(&package, &packages_dir, "installed package")?;
        discovery.record_identity(&package, &metadata)?;
        let package_name = package
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                format!(
                    "installed package name is not valid UTF-8: {}",
                    package.display()
                )
            })?
            .replace('-', "_");
        let Some(source_root) = optional_directory(
            &package.join("src"),
            &package,
            "installed-package source root",
        )?
        else {
            continue;
        };
        discovery.collect(&source_root, &source_root, Some(&package_name), 0, out)?;
    }
    Ok(())
}

struct InstalledCatalog {
    sources: Vec<DiscoveredSource>,
    exact: BTreeMap<String, Vec<usize>>,
    short: BTreeMap<String, Vec<usize>>,
}

impl InstalledCatalog {
    fn new(mut sources: Vec<DiscoveredSource>) -> Self {
        sort_sources(&mut sources);
        let mut exact: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut short: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, source) in sources.iter().enumerate() {
            exact
                .entry(source.module_id.clone())
                .or_default()
                .push(index);
            if let Some(alias) = &source.short_import {
                short.entry(alias.clone()).or_default().push(index);
            }
        }
        Self {
            sources,
            exact,
            short,
        }
    }
}

fn discover_load_sources(
    root: &Path,
    include_tests: bool,
) -> Result<(Vec<DiscoveredSource>, InstalledCatalog, Discovery), String> {
    let (project_root, mut discovery, project) = discover_project_sources(root, include_tests)?;
    let mut installed = Vec::new();
    discover_installed_sources(root, &project_root, &mut discovery, &mut installed)?;
    Ok((project, InstalledCatalog::new(installed), discovery))
}

fn ambiguous_installed_import(
    requested: &str,
    origin: &str,
    indices: &[usize],
    catalog: &InstalledCatalog,
) -> String {
    let candidates = indices
        .iter()
        .map(|index| catalog.sources[*index].path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "ambiguous installed import '{requested}' in {origin}: {candidates}; use the package-qualified physical module path"
    )
}

fn installed_import(
    path: &[String],
    project_package: &str,
    origin: &str,
    catalog: &InstalledCatalog,
) -> Result<Option<(usize, String)>, String> {
    let Some(package) = path.first() else {
        return Ok(None);
    };
    if path.len() < 2 || package == "std" || package == project_package {
        return Ok(None);
    }
    let requested = path.join(".");
    let candidates = catalog.exact.get(&requested).or_else(|| {
        if path.len() == 2 {
            catalog.short.get(&requested)
        } else {
            None
        }
    });
    let Some(candidates) = candidates else {
        return Ok(None);
    };
    match candidates.as_slice() {
        [index] => Ok(Some((*index, requested))),
        _ => Err(ambiguous_installed_import(
            &requested, origin, candidates, catalog,
        )),
    }
}

fn enqueue_installed_imports(
    module: &Module,
    origin: &str,
    project_package: &str,
    catalog: &InstalledCatalog,
    pending: &mut BTreeSet<usize>,
    aliases: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    for decl in &module.decls {
        let DeclKind::Import {
            module: path,
            membrane,
            ..
        } = &decl.kind
        else {
            continue;
        };
        if membrane.is_foreign() {
            continue;
        }
        let Some((index, requested)) = installed_import(path, project_package, origin, catalog)?
        else {
            continue;
        };
        let target = catalog.sources[index].module_id.clone();
        if let Some(previous) = aliases.insert(requested.clone(), target.clone()) {
            if previous != target {
                return Err(format!(
                    "installed import alias '{requested}' resolves to both '{previous}' and '{target}'"
                ));
            }
        }
        pending.insert(index);
    }
    Ok(())
}

fn read_discovered_source(
    source: &DiscoveredSource,
    aggregate_bytes: &mut u64,
) -> Result<String, String> {
    let metadata = safe_metadata(&source.path)?;
    if is_link(&metadata) || !metadata.is_file() {
        return Err(format!(
            "source is no longer a regular file: {}",
            source.path.display()
        ));
    }
    let canonical = canonical_within(&source.path, &source.source_root, "source file")?;
    let identity = file_identity(&canonical, &metadata)?;
    if identity != source.identity || metadata.len() != source.bytes {
        return Err(format!(
            "source changed during project loading: {}",
            source.path.display()
        ));
    }

    let mut file = File::open(&canonical)
        .map_err(|error| format!("cannot open source {}: {error}", canonical.display()))?;
    let open_metadata = file.metadata().map_err(|error| {
        format!(
            "cannot inspect open source {}: {error}",
            canonical.display()
        )
    })?;
    if !open_metadata.is_file()
        || file_identity(&canonical, &open_metadata)? != source.identity
        || open_metadata.len() != source.bytes
    {
        return Err(format!(
            "source changed while it was opened: {}",
            canonical.display()
        ));
    }
    let mut bytes =
        Vec::with_capacity((source.bytes as usize).min(LOADER_MAX_SOURCE_BYTES as usize));
    file.by_ref()
        .take(LOADER_MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read source {}: {error}", canonical.display()))?;
    if bytes.len() as u64 > LOADER_MAX_SOURCE_BYTES {
        return Err(format!(
            "source exceeds maximum {LOADER_MAX_SOURCE_BYTES} bytes while reading: {}",
            canonical.display()
        ));
    }
    let final_metadata = file
        .metadata()
        .map_err(|error| format!("cannot re-inspect source {}: {error}", canonical.display()))?;
    if file_identity(&canonical, &final_metadata)? != source.identity
        || final_metadata.len() != source.bytes
        || bytes.len() as u64 != source.bytes
    {
        return Err(format!(
            "source changed while it was read: {}",
            canonical.display()
        ));
    }
    *aggregate_bytes = aggregate_bytes
        .checked_add(bytes.len() as u64)
        .ok_or_else(|| "aggregate source byte count overflow".to_string())?;
    if *aggregate_bytes > LOADER_MAX_AGGREGATE_SOURCE_BYTES {
        return Err(format!(
            "project exceeds maximum {LOADER_MAX_AGGREGATE_SOURCE_BYTES} aggregate source bytes while reading"
        ));
    }
    String::from_utf8(bytes).map_err(|error| {
        format!(
            "source is not valid UTF-8 ({}): {error}",
            canonical.display()
        )
    })
}

fn parse_discovered_source(
    source: &DiscoveredSource,
    aggregate_bytes: &mut u64,
) -> Result<(String, String, Module), String> {
    let text = read_discovered_source(source, aggregate_bytes)?;
    let module = parser::parse(&text).map_err(|error| {
        let map = sema_core::span::SourceMap::new(&text);
        let (line, column) = map.locate(error.span.start);
        format!(
            "{}:{line}:{column}: parse error: {}",
            source.path.display(),
            error.message
        )
    })?;
    Ok((source.module_id.clone(), text, module))
}

type LoadedSources = (
    Vec<(String, String, Module)>,
    BTreeMap<String, PathBuf>,
    BTreeMap<String, String>,
);

fn short_module_aliases<'a>(module_ids: impl Iterator<Item = &'a str>) -> BTreeMap<String, String> {
    let module_ids = module_ids.collect::<Vec<_>>();
    let exact = module_ids.iter().copied().collect::<BTreeSet<_>>();
    let mut candidates = BTreeMap::<&str, Vec<&str>>::new();
    for module_id in &module_ids {
        let stem = module_id.rsplit('.').next().unwrap_or(module_id);
        if *module_id != stem {
            candidates.entry(stem).or_default().push(module_id);
        }
    }
    candidates
        .into_iter()
        .filter(|(stem, modules)| modules.len() == 1 && !exact.contains(stem))
        .map(|(stem, modules)| (stem.to_string(), modules[0].to_string()))
        .collect()
}

fn load_reachable_sources(root: &Path, project_package: &str) -> Result<LoadedSources, String> {
    let (project_sources, catalog, _) = discover_load_sources(root, false)?;
    let mut aggregate_bytes = 0;
    let mut parsed = Vec::new();
    let mut source_paths = BTreeMap::new();
    let mut aliases = short_module_aliases(
        project_sources
            .iter()
            .map(|source| source.module_id.as_str()),
    );
    let mut pending = BTreeSet::new();

    for source in &project_sources {
        let loaded = parse_discovered_source(source, &mut aggregate_bytes)?;
        enqueue_installed_imports(
            &loaded.2,
            &source.module_id,
            project_package,
            &catalog,
            &mut pending,
            &mut aliases,
        )?;
        if source_paths
            .insert(source.module_id.clone(), source.path.clone())
            .is_some()
        {
            return Err(format!(
                "duplicate runtime module identity '{}'",
                source.module_id
            ));
        }
        parsed.push(loaded);
    }

    let mut loaded_installed = BTreeSet::new();
    while let Some(index) = pending.pop_first() {
        if !loaded_installed.insert(index) {
            continue;
        }
        let source = &catalog.sources[index];
        let loaded = parse_discovered_source(source, &mut aggregate_bytes)?;
        enqueue_installed_imports(
            &loaded.2,
            &source.module_id,
            project_package,
            &catalog,
            &mut pending,
            &mut aliases,
        )?;
        if let Some(previous) = source_paths.insert(source.module_id.clone(), source.path.clone()) {
            return Err(format!(
                "ambiguous installed module identity '{}': {} and {}",
                source.module_id,
                previous.display(),
                source.path.display()
            ));
        }
        parsed.push(loaded);
    }
    parsed.sort_by(|left, right| left.0.cmp(&right.0));
    Ok((parsed, source_paths, aliases))
}

/// Discover project modules as `(physical_module_id, path)`: `src/` recursively,
/// plus `tests/` when `include_tests` (check/assure run test modules; a plain
/// `run` does not). Nested modules retain their relative path identity.
pub(crate) fn discover_project_modules(
    root: &Path,
    include_tests: bool,
) -> Result<Vec<(String, PathBuf)>, String> {
    let (_, _, files) = discover_project_sources(root, include_tests)?;
    Ok(files
        .into_iter()
        .map(|source| (source.module_id, source.path))
        .collect())
}

/// The import spelling rule shared by execution and non-executing tools.
pub fn import_identity(
    path: &[String],
    package: &str,
    aliases: &BTreeMap<String, String>,
) -> String {
    let key = import_key(path, package);
    if crate::visibility::stdlib_stem(path).is_some() {
        return key.into_owned();
    }
    aliases
        .get(key.as_ref())
        .cloned()
        .unwrap_or_else(|| key.into_owned())
}

pub(crate) fn import_key<'a>(path: &'a [String], package: &str) -> std::borrow::Cow<'a, str> {
    if let Some(stem) = crate::visibility::stdlib_stem(path) {
        return stem.into();
    }
    let path = if path.first().map(String::as_str) == Some(package) {
        &path[1..]
    } else {
        path
    };
    if let [name] = path {
        name.as_str().into()
    } else {
        path.join(".").into()
    }
}

pub fn ambient_namespace(name: &str) -> bool {
    crate::prelude::NAMESPACES.contains(&name)
}

pub fn native_module_names() -> impl Iterator<Item = &'static str> {
    crate::prelude::NAMESPACES
        .iter()
        .chain(crate::prelude::STDLIB_MODULES.iter())
        .copied()
}

pub fn native_import(path: &[String], named: bool) -> bool {
    !named
        && path.len() == 1
        && (ambient_namespace(&path[0]) || crate::prelude::is_stdlib_module(&path[0]))
}

/// A bounded source snapshot. Parsing is cached by exact source contents; invalid
/// overlays replace the AST rather than retaining last-good semantic edges.
#[derive(Clone)]
pub struct StaticSource {
    pub name: String,
    pub path: Option<PathBuf>,
    pub kind: &'static str,
    pub text: std::sync::Arc<str>,
    pub module: Option<std::sync::Arc<Module>>,
    pub tokens: std::sync::Arc<Vec<sema_core::token::Token>>,
    pub error: Option<(sema_core::span::Span, String)>,
}

#[derive(Default)]
pub struct StaticSourceCache {
    sources: BTreeMap<String, StaticSource>,
}

pub struct StaticCatalog {
    pub root: PathBuf,
    pub package: String,
    pub sources: Vec<StaticSource>,
    pub aliases: BTreeMap<String, String>,
    /// Available, not necessarily reachable: discovery never parses unused packages.
    pub available: Vec<(String, Option<PathBuf>, &'static str)>,
    pub lint_options: crate::lint::LintOptions,
}

impl StaticSourceCache {
    /// Source bytes retained by the cache, including failed-generation safety checks.
    pub fn retained_source_bytes(&self) -> usize {
        self.sources.values().map(|source| source.text.len()).sum()
    }
    fn parse(
        &mut self,
        name: String,
        path: Option<PathBuf>,
        kind: &'static str,
        text: String,
    ) -> StaticSource {
        let key = path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| format!("sema:stdlib/{name}"));
        if let Some(old) = self.sources.get(&key) {
            if old.text.as_ref() == text && old.name == name {
                return old.clone();
            }
        }
        let (module, tokens, error) = match parser::parse_with_tokens(&text) {
            Ok((module, tokens)) => (Some(std::sync::Arc::new(module)), tokens, None),
            Err(error) => (None, Vec::new(), Some((error.span, error.message))),
        };
        let source = StaticSource {
            name,
            path,
            kind,
            text: text.into(),
            module,
            tokens: std::sync::Arc::new(tokens),
            error,
        };
        self.sources.insert(key, source.clone());
        source
    }
}

/// Discover/check source only. This function cannot construct an interpreter,
/// evaluate declarations, resolve credentials, run providers, or fetch packages.
pub fn static_catalog(
    root: &Path,
    overlays: &BTreeMap<PathBuf, String>,
    cache: &mut StaticSourceCache,
) -> Result<StaticCatalog, String> {
    let result = static_catalog_inner(root, overlays, cache);
    if result.is_err() {
        cache.sources.clear();
    }
    result
}

fn static_catalog_inner(
    root: &Path,
    overlays: &BTreeMap<PathBuf, String>,
    cache: &mut StaticSourceCache,
) -> Result<StaticCatalog, String> {
    let root = canonical_project_root(root)?;
    let package = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .replace('-', "_");
    let lint_options = static_lint_options(&root)?;
    let (project, installed, mut discovery) = discover_load_sources(&root, true)?;
    let mut aliases = BTreeMap::new();
    let mut sources = Vec::new();
    let mut pending = BTreeSet::new();
    let mut bytes = 0;
    let mut virtual_directories = BTreeSet::new();
    for source in project.iter().chain(installed.sources.iter()) {
        if let Some(text) = overlays.get(&source.path) {
            if text.len() as u64 > LOADER_MAX_SOURCE_BYTES {
                return Err("overlay exceeds source limit".into());
            }
            discovery.aggregate_bytes =
                discovery.aggregate_bytes - source.bytes + text.len() as u64;
            if discovery.aggregate_bytes > LOADER_MAX_AGGREGATE_SOURCE_BYTES {
                return Err("overlays exceed aggregate catalog source limit".into());
            }
        }
    }
    for (path, text) in overlays {
        if project.iter().any(|s| &s.path == path) || path.extension().is_none_or(|e| e != "sema") {
            continue;
        }
        let (source_root, kind) = if path.starts_with(root.join("src")) {
            (root.join("src"), "project")
        } else if path.starts_with(root.join("tests")) {
            (root.join("tests"), "test")
        } else {
            continue;
        };
        let relative = path.strip_prefix(&source_root).map_err(|e| e.to_string())?;
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("overlay path escapes source root".into());
        }
        let directories = relative.parent().unwrap_or_else(|| Path::new(""));
        if directories
            .components()
            .any(|c| excluded_source_directory(c.as_os_str()))
        {
            continue;
        }
        if directories.components().count() > LOADER_MAX_DIRECTORY_DEPTH {
            return Err("overlay exceeds maximum directory depth".into());
        }
        if path
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .take_while(|p| *p != root)
            .any(|p| p != source_root && p.join("sema.toml").is_file())
        {
            continue;
        }
        for parent in path
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .take_while(|p| p.starts_with(&root))
        {
            if parent.exists() && is_link(&safe_metadata(parent)?) {
                return Err(format!(
                    "overlay parent symlink is forbidden: {}",
                    parent.display()
                ));
            }
        }
        if text.len() as u64 > LOADER_MAX_SOURCE_BYTES {
            return Err("overlay exceeds source limit".into());
        }
        if discovery.module_count >= LOADER_MAX_MODULES {
            return Err("overlay exceeds combined catalog module limit".into());
        }
        discovery.module_count += 1;
        discovery.aggregate_bytes += text.len() as u64;
        if discovery.aggregate_bytes > LOADER_MAX_AGGREGATE_SOURCE_BYTES {
            return Err("overlay exceeds aggregate catalog source limit".into());
        }
        discovery.record_entry(path)?;
        let mut directory = source_root.clone();
        if !directory.exists() && virtual_directories.insert(directory.clone()) {
            discovery.record_directory(&directory)?;
        }
        for component in directories.components() {
            directory.push(component.as_os_str());
            if !directory.exists() && virtual_directories.insert(directory.clone()) {
                discovery.record_entry(&directory)?;
                discovery.record_directory(&directory)?;
            }
        }
        bytes += text.len() as u64;
        let name = relative
            .with_extension("")
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(".");
        if project.iter().any(|s| s.module_id == name)
            || sources.iter().any(|s: &StaticSource| s.name == name)
        {
            return Err(format!("duplicate overlay module identity '{name}'"));
        }
        let parsed = cache.parse(name, Some(path.clone()), kind, text.clone());
        if let Some(module) = &parsed.module {
            enqueue_installed_imports(
                module,
                &parsed.name,
                &package,
                &installed,
                &mut pending,
                &mut aliases,
            )?;
        }
        sources.push(parsed);
    }
    let project_aliases = short_module_aliases(
        project
            .iter()
            .map(|s| s.module_id.as_str())
            .chain(sources.iter().map(|s| s.name.as_str())),
    );
    aliases.extend(project_aliases);
    let mut admit = |source: &DiscoveredSource, kind| -> Result<StaticSource, String> {
        let text = if let Some(text) = overlays.get(&source.path) {
            if text.len() as u64 > LOADER_MAX_SOURCE_BYTES {
                return Err(format!(
                    "overlay exceeds source limit: {}",
                    source.path.display()
                ));
            }
            bytes += text.len() as u64;
            if bytes > LOADER_MAX_AGGREGATE_SOURCE_BYTES {
                return Err("overlays exceed aggregate source limit".into());
            }
            text.clone()
        } else {
            read_discovered_source(source, &mut bytes)?
        };
        Ok(cache.parse(
            source.module_id.clone(),
            Some(source.path.clone()),
            kind,
            text,
        ))
    };
    for source in &project {
        let kind = if source.path.starts_with(root.join("tests")) {
            "test"
        } else {
            "project"
        };
        let parsed = admit(source, kind)?;
        if let Some(module) = &parsed.module {
            enqueue_installed_imports(
                module,
                &source.module_id,
                &package,
                &installed,
                &mut pending,
                &mut aliases,
            )?;
        }
        sources.push(parsed);
    }
    let mut seen = BTreeSet::new();
    while let Some(index) = pending.pop_first() {
        if !seen.insert(index) {
            continue;
        }
        let source = &installed.sources[index];
        let parsed = admit(source, "installed")?;
        if let Some(module) = &parsed.module {
            enqueue_installed_imports(
                module,
                &source.module_id,
                &package,
                &installed,
                &mut pending,
                &mut aliases,
            )?;
        }
        if sources.iter().any(|s| s.name == parsed.name) {
            return Err(format!("duplicate module identity '{}'", parsed.name));
        }
        sources.push(parsed);
    }
    let mut examined = 0;
    while examined < sources.len() {
        let mut wanted = BTreeSet::new();
        if let Some(module) = &sources[examined].module {
            for decl in &module.decls {
                if let DeclKind::Import {
                    module: path,
                    membrane,
                    ..
                } = &decl.kind
                {
                    if !membrane.is_foreign() {
                        wanted.insert(import_identity(path, &package, &aliases));
                    }
                }
            }
        }
        examined += 1;
        for name in wanted {
            if sources.iter().any(|s| s.name == name) {
                continue;
            }
            if let Some((_, text)) = crate::stdlib::STDLIB.iter().find(|(stem, _)| *stem == name) {
                sources.push(cache.parse(name, None, "stdlib", (*text).to_owned()));
            }
        }
    }
    sources.sort_by(|a, b| a.name.cmp(&b.name));
    let live: BTreeSet<_> = sources
        .iter()
        .map(|s| {
            s.path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| format!("sema:stdlib/{}", s.name))
        })
        .collect();
    cache.sources.retain(|key, _| live.contains(key));
    let mut available: Vec<_> = installed
        .sources
        .iter()
        .map(|s| (s.module_id.clone(), Some(s.path.clone()), "installed"))
        .collect();
    available.extend(
        crate::stdlib::STDLIB
            .iter()
            .map(|(name, _)| ((*name).to_owned(), None, "stdlib")),
    );
    Ok(StaticCatalog {
        root,
        package,
        sources,
        aliases,
        available,
        lint_options,
    })
}

/// Canonical embedded sources, for explicit stdlib reflection (not project shadows).
pub fn embedded_sources() -> impl Iterator<Item = (&'static str, &'static str)> {
    crate::stdlib::STDLIB.iter().copied()
}

pub fn embedded_source(name: &str) -> Option<&'static str> {
    crate::stdlib::STDLIB
        .iter()
        .find(|(stem, _)| *stem == name)
        .map(|(_, text)| *text)
}

/// Read one admitted project/test/installed source without parsing or executing it.
pub fn static_source_text(root: &Path, path: &Path) -> Result<String, String> {
    let (project, installed, _) = discover_load_sources(root, true)?;
    let source = project
        .iter()
        .chain(installed.sources.iter())
        .find(|source| source.path == path)
        .ok_or_else(|| "source URI is not in the bounded project catalog".to_string())?;
    read_discovered_source(source, &mut 0)
}

pub fn static_lint_options(root: &Path) -> Result<crate::lint::LintOptions, String> {
    crate::lint::LintOptions::from_toml(&crate::config::read_config(root)?.unwrap_or_default())
        .map_err(|error| format!("LINT001: {error}"))
}

/// Explicit generation-checked source fix. The original inode is retained in a
/// private recovery directory, protecting writes through an editor's old handle.
pub fn replace_static_source(
    root: &Path,
    path: &Path,
    expected: &str,
    replacement: &str,
) -> Result<PathBuf, String> {
    if replacement.len() as u64 > LOADER_MAX_SOURCE_BYTES {
        return Err("fixed source exceeds source limit".into());
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let root = canonical_project_root(root)?;
        let (project, _, discovery) = discover_load_sources(&root, true)?;
        let source = project
            .iter()
            .find(|source| source.path == path)
            .ok_or("fix target is not an admitted project/test source")?;
        let root_id = discovery
            .visited
            .iter()
            .find(|(_, path)| path.as_path() == root.as_path())
            .map(|(identity, _)| *identity)
            .ok_or("project root identity is absent from discovery")?;
        let relative = path.strip_prefix(&root).map_err(|e| e.to_string())?;
        crate::confined_fs::replace_checked(
            &root,
            relative,
            expected.as_bytes(),
            replacement.as_bytes(),
            root_id,
            source.identity,
            |stage| {
                #[cfg(test)]
                source_fix_hook(stage);
                #[cfg(not(test))]
                let _ = stage;
            },
        )
        .map(|recovery| root.join(recovery))
        .map_err(|error| {
            format!(
                "{}: {error}",
                if error.kind() == std::io::ErrorKind::Unsupported {
                    "FixUnsupported"
                } else {
                    "FixRefused"
                }
            )
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (root, path, expected);
        Err("FixUnsupported: this platform lacks the required descriptor-relative exclusive publication; use versioned LSP edits".into())
    }
}

fn invalid_provider(module: &str, function: &str) -> String {
    format!("@provides on {module}.{function} requires exactly one non-empty string literal")
}

impl Interp {
    /// Construct an interpreter and load every module of a project.
    pub fn load(root: &Path) -> Result<Interp, String> {
        Self::load_with_run_context(root, RunContext::default())
    }

    fn load_with_program_args(root: &Path, args: &[String]) -> Result<Interp, String> {
        Self::load_with_options(root, RunContext::default(), None, None, args)
    }

    /// Load a project while DAP owns the process protocol. Decorators and
    /// module-level statements execute during loading, before the live debugger
    /// state exists, so this installs an early output/restriction guard.
    pub(crate) fn load_for_debug(
        root: &Path,
        bootstrap: crate::dap::DebugBootstrap,
    ) -> Result<Interp, String> {
        Self::load_with_options(root, RunContext::default(), Some(bootstrap), None, &[])
    }

    /// Load a project and invoke `hook` with the published run directory
    /// before any module top-level statement runs.
    pub(crate) fn load_with_publish_hook(root: &Path, hook: PublishHook) -> Result<Interp, String> {
        Self::load_with_options(root, RunContext::default(), None, Some(hook), &[])
    }

    fn load_with_run_context(root: &Path, run_context: RunContext) -> Result<Interp, String> {
        Self::load_with_options(root, run_context, None, None, &[])
    }

    fn load_with_options(
        root: &Path,
        run_context: RunContext,
        debug_bootstrap: Option<crate::dap::DebugBootstrap>,
        publish_hook: Option<PublishHook>,
        program_args: &[String],
    ) -> Result<Interp, String> {
        let canonical_root = canonical_project_root(root)?;
        let root = canonical_root.as_path();
        let pkg = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("app")
            .replace('-', "_");
        // Project modules are eager. Installed-package modules are only read,
        // parsed, registered, and executed when transitively reachable from a
        // project import. The discovery pass still enforces filesystem quotas
        // and confinement across the complete installed store.
        let (parsed, source_paths, module_aliases) = load_reachable_sources(root, &pkg)?;
        // Children never capture; everyone else captures only via the explicit
        // config/env opt-in. A DAP bootstrap gets no implicit capture.
        let source_capture = if run_context.is_child() {
            SourceCapture::Disabled
        } else {
            SourceCapture::Configured
        };
        let mut interp = Interp::build_from_modules_with_run_context(
            root,
            &pkg,
            parsed,
            run_context,
            debug_bootstrap,
            module_aliases,
            source_capture,
            publish_hook,
            program_args,
        )?;
        interp.source_paths = source_paths;
        Ok(interp)
    }

    /// Build an interpreter from already-parsed modules (LANGUAGE §5.36). Shared
    /// by `load` (from disk) and by tools that mutate ASTs in memory.
    pub(crate) fn build_from_modules(
        root: &Path,
        pkg: &str,
        mut parsed: Vec<(String, String, Module)>,
    ) -> Result<Interp, String> {
        // Reentry keeps supplied (possibly mutated) ASTs authoritative, while
        // admitting the same transitive installed imports as disk execution.
        let project_root = canonical_project_root(root)?;
        let mut discovery = Discovery::default();
        discovery.record_identity(&project_root, &safe_metadata(&project_root)?)?;
        let mut sources = Vec::new();
        discover_installed_sources(root, &project_root, &mut discovery, &mut sources)?;
        let catalog = InstalledCatalog::new(sources);
        let mut module_aliases =
            short_module_aliases(parsed.iter().map(|(name, _, _)| name.as_str()));
        let mut pending = BTreeSet::new();
        for (name, _, module) in &parsed {
            enqueue_installed_imports(
                module,
                name,
                pkg,
                &catalog,
                &mut pending,
                &mut module_aliases,
            )?;
        }
        let mut admitted = BTreeSet::new();
        let mut bytes = 0;
        while let Some(index) = pending.pop_first() {
            if !admitted.insert(index) {
                continue;
            }
            let source = &catalog.sources[index];
            if parsed.iter().any(|(name, _, _)| name == &source.module_id) {
                continue;
            }
            let loaded = parse_discovered_source(source, &mut bytes)?;
            enqueue_installed_imports(
                &loaded.2,
                &source.module_id,
                pkg,
                &catalog,
                &mut pending,
                &mut module_aliases,
            )?;
            parsed.push(loaded);
        }
        Self::build_from_modules_with_run_context(
            root,
            pkg,
            parsed,
            RunContext::default(),
            None,
            module_aliases,
            SourceCapture::Disabled,
            None,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_from_modules_with_run_context(
        root: &Path,
        pkg: &str,
        parsed: Vec<(String, String, Module)>,
        run_context: RunContext,
        debug_bootstrap: Option<crate::dap::DebugBootstrap>,
        module_aliases: BTreeMap<String, String>,
        source_capture: SourceCapture,
        publish_hook: Option<PublishHook>,
        program_args: &[String],
    ) -> Result<Interp, String> {
        let pkg = pkg.to_string();
        // Load project config + smart defaults (§5.38); missing file ⇒ defaults.
        let config = crate::config::Config::load(root)?;
        let lean_selection = crate::lean::LeanKernelSelection::capture();
        // Zero capture work unless explicitly requested: no lineage vectors, no
        // clones, no hashing, no snapshot directory. `journal.level = "off"`
        // always wins because capture evidence lives inside the run store.
        let capture_sources = crate::journal::JOURNAL_COMPILED_IN
            && config.journal_level != JournalLevel::Off
            && match source_capture {
                SourceCapture::Disabled => false,
                SourceCapture::Configured => {
                    config.source_capture || crate::config::debug_source_env()?
                }
            };

        // Build the effective base module set before any snapshot work. Embedded
        // stdlib text is captured alongside project/package text; a user shadow
        // is classified explicitly rather than silently omitted from provenance.
        let user_stems = parsed
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect::<BTreeSet<_>>();
        let mut embedded_stdlib: Vec<String> = Vec::new();
        let mut shadowed_stdlib: Vec<String> = Vec::new();
        let mut all_parsed = Vec::new();
        for (stem, source) in crate::stdlib::STDLIB {
            if user_stems.contains(stem) {
                if capture_sources {
                    shadowed_stdlib.push(stem.to_string());
                }
                continue;
            }
            let module = parser::parse(source).map_err(|error| {
                format!("stdlib module '{stem}': parse error: {}", error.message)
            })?;
            embedded_stdlib.push(stem.to_string());
            all_parsed.push((stem.to_string(), source.to_string(), module));
        }
        all_parsed.extend(parsed);
        let parsed = all_parsed;
        let wire_catalog =
            crate::service::WireCatalog::from_modules(parsed.iter().map(|(_, _, module)| module));
        let mut publish_hook = publish_hook;
        let journal = Journal::new_pending(root, &pkg, run_context)?;

        let mut interp = Interp {
            root: root.to_path_buf(),
            pkg,
            program_args: program_args.to_vec(),
            sources: BTreeMap::new(),
            source_paths: BTreeMap::new(),
            module_envs: BTreeMap::new(),
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            suites: BTreeMap::new(),
            services: BTreeMap::new(),
            wire_catalog,
            service_handshakes: BTreeSet::new(),
            next_service_call_id: 1,
            traits: BTreeMap::new(),
            conformances: BTreeMap::new(),
            bridges: BTreeMap::new(),
            operators: Vec::new(),
            monitors: BTreeMap::new(),
            monitor_suites: BTreeMap::new(),
            monitor_state: BTreeMap::new(),
            collectors: BTreeMap::new(),
            protocols: BTreeMap::new(),
            equations: Vec::new(),
            equation_homes: BTreeMap::new(),
            equation_scopes: BTreeMap::new(),
            equations_generation: 0,
            math_funcs: std::cell::RefCell::new(None),
            equation_kernels: std::cell::RefCell::new(Default::default()),
            methods: BTreeMap::new(),
            journal,
            engine: DeterministicEngine::new(config.seed),
            config,
            lean_selection,
            lean_evidence: BTreeMap::new(),
            smt_evidence: BTreeMap::new(),
            cas_evidence: BTreeMap::new(),
            // Strict mode surfaces recoverable degradations as errors (§5.40).
            strict: std::env::var("SEMA_STRICT").ok().as_deref() == Some("1"),
            suppress_program_output: false,
            contract_failures: Vec::new(),
            policies: Vec::new(),
            effect_stack: Vec::new(),
            effect_scope_stack: Vec::new(),
            effect_context: Rc::new(()),
            pipelines: Vec::new(),
            di_cache: BTreeMap::new(),
            singletons: BTreeMap::new(),
            module_policies: BTreeMap::new(),
            template_sink: None,
            active_container: None,
            depth: 0,
            meter_stack: Vec::new(),
            budget_stack: Vec::new(),
            memory: BTreeMap::new(),
            db_conn: None,
            // Opt-in bytecode VM: `SEMA_VM=1` runs compilable functions on the
            // VM. Default off — the tree-walker is the reference until proven.
            use_vm: std::env::var("SEMA_VM").ok().as_deref() == Some("1"),
            chunks: std::collections::HashMap::new(),
            execution_counters: Default::default(),
            mcp_sessions: Vec::new(),
            real: crate::realmodel::RealBackend::new(),
            py: None,
            cas: None,
            py_objects: BTreeMap::new(),
            bridge_loaded: std::collections::BTreeSet::new(),
            js: None,
            c_libs: BTreeMap::new(),
            c_compilers: BTreeMap::new(),
            sandbox_scratch: Vec::new(),
            last_error: None,
            dbg: None,
            debug_bootstrap,
            contract_depth: 0,
            capability_providers: BTreeMap::new(),
            active_providers: std::collections::BTreeSet::new(),
            complete_provider_boundary: false,
            complete_verifiers: None,
            complete_verifier_turn: None,
            sealed_policies: 0,
            root_admin: false,
            root_approval: Vec::new(),
            root_denied_commands: Vec::new(),
            policy_endpoint: None,
            frame_taint: Vec::new(),
            root_allow_net: false,
            root_allow_fs_write: false,
            next_task_id: 1,
            task_owners: Vec::new(),
            task_spawn_counts: BTreeMap::new(),
            replay_sites: BTreeMap::new(),
            inferred_tools: BTreeMap::new(),
            circuit_stack: Vec::new(),
            supervise_observations: Vec::new(),
            observation_call_ordinal: 0,
            observation_started: std::time::Instant::now(),
            observation_call_stack: Vec::new(),
            current_spawn_depth: 0,
            admitted_model: None,
            supervise_windows: std::collections::HashMap::new(),
            current_work_parent: None,
            totality_verified: std::collections::BTreeSet::new(),
        };

        // Configure the audit trail from the project's journal preset (§6.5) and
        // open the period-of-use with a run-start record (EU AI Act Art. 12).
        let level = interp.config.journal_level;
        interp.journal.set_level(level);
        interp
            .journal
            .set_retention_days(interp.config.retention_days);
        let pkg_name = interp.pkg.clone();
        interp
            .journal
            .run_start(&pkg_name, env!("CARGO_PKG_VERSION"));

        // Register the pre-parsed modules.
        let mut modules: Vec<(String, Module)> = Vec::new();
        for (name, src, module) in parsed {
            interp.sources.insert(name.clone(), src);
            interp.module_envs.insert(name.clone(), Env::new());
            modules.push((name, module));
        }
        let view: Vec<(&str, &Module)> = modules
            .iter()
            .map(|(name, module)| (name.as_str(), module))
            .collect();
        let stdlib: Vec<(&str, &Module)> = view
            .iter()
            .copied()
            .filter(|(name, _)| embedded_stdlib.iter().any(|stem| stem == name))
            .collect();
        let imports = crate::check::resolved_import_names(&interp.pkg, &view, &stdlib, None);
        let asts: Vec<&Module> = view.iter().map(|(_, module)| *module).collect();
        let rows = crate::typecheck::infer_effects_with_imports(&asts, &imports);
        for (index, (name, _)) in view.iter().enumerate() {
            for (span, row) in rows.proven(index) {
                interp.inferred_tools.insert(
                    (name.to_string(), span),
                    crate::replay_identity::effect_row(&row)?,
                );
            }
        }
        let (_, sites) = crate::replay_identity::project(&interp.sources, &interp.config)?;
        interp.replay_sites = sites;
        crate::circuit::validate_reentry(&interp.root, &interp.sources, &interp.config)?;
        interp.equation_scopes = crate::check::equation_scopes(&interp.pkg, &view);
        let (monitor_targets, monitor_errors) =
            crate::check::monitor_targets(&interp.pkg, &view, true);
        if let Some((module, span, message)) = monitor_errors.into_iter().next() {
            return Err(format!(
                "ClauseError: {message} [{}]",
                interp.locate(&module, span)
            ));
        }
        for (module, monitor, target_module, target_span) in monitor_targets {
            interp
                .monitors
                .entry(target_module)
                .or_default()
                .entry(target_span)
                .or_default()
                .push(format!("{module}::{monitor}"));
        }

        let mut load_stage = "declaration_registration";
        let load_result = (|| -> Result<(), String> {
            // Pass 1: register declarations and bind own-module names.
            for (name, module) in &modules {
                interp.register_module(name, module)?;
            }
            let arg_suites = interp
                .suites
                .values()
                .filter(|suite| suite.decl.kw == SuiteKind::Args)
                .collect::<Vec<_>>();
            let mut specs = BTreeMap::new();
            for suite in &arg_suites {
                for (option, spec) in crate::calls::program_arg_specs(&suite.decl.body)? {
                    if specs.insert(option.clone(), spec).is_some() {
                        return Err(format!(
                            "ArgParseError: duplicate option declaration {option}"
                        ));
                    }
                }
            }
            let argument_help = crate::calls::program_args_help(&specs);
            if interp
                .program_args
                .iter()
                .any(|argument| argument == "--help")
            {
                load_stage = "program_argument_help";
                return Err(format!("ArgParseHelp: {argument_help}"));
            }
            load_stage = "program_argument_validation";
            if arg_suites.is_empty() {
                if let Some(argument) = interp.program_args.first() {
                    return Err(format!(
                        "ArgParseError: unknown program argument {argument}\n{argument_help}"
                    ));
                }
            } else {
                for suite in arg_suites {
                    crate::calls::validate_program_args(
                        &interp.program_args,
                        &suite.decl.body,
                        Some(&specs),
                    )
                    .map_err(|error| format!("ArgParseError: {error}\n{argument_help}"))?;
                }
            }
            // Budgets and duration clauses fail the same way with or without
            // `sema check` (§5.54): the first problem is a load error.
            load_stage = "budget_validation";
            for (name, module) in &modules {
                if let Some((span, message)) =
                    crate::budget::validate_module(module).into_iter().next()
                {
                    return Err(format!(
                        "BudgetError: {message} [{}]",
                        interp.locate(name, span)
                    ));
                }
            }
            // `by X` resolves (D151) the same way at load as in `sema check`:
            // an unresolvable binding never reaches a call.
            load_stage = "model_binding_validation";
            let capabilities: BTreeSet<String> = interp.config.models.keys().cloned().collect();
            let named_view: Vec<(&str, &Module)> = modules
                .iter()
                .map(|(name, module)| (name.as_str(), module))
                .collect();
            for (name, module) in &modules {
                if let Some((span, message)) = crate::budget::by_bindings(
                    module,
                    &named_view,
                    &interp.pkg,
                    true,
                    &capabilities,
                )
                .into_iter()
                .next()
                {
                    return Err(format!(
                        "ModelBindingError: {message} [{}]",
                        interp.locate(name, span)
                    ));
                }
            }
            // Closed clause vocabularies (§3.6, D152): a clause nothing reads is
            // a load error, so it can never reach the runtime as a no-op.
            load_stage = "clause_validation";
            for (name, module) in &modules {
                if let Some((span, message)) =
                    crate::clauses::validate_module(module).into_iter().next()
                {
                    return Err(format!(
                        "ClauseError: {message} [{}]",
                        interp.locate(name, span)
                    ));
                }
            }
            load_stage = "service_implementation_validation";
            for (_, module) in &modules {
                for declaration in &module.decls {
                    if let DeclKind::Impl(implementation) = &declaration.kind {
                        crate::service::validate_service_implementation(
                            implementation,
                            &interp.services,
                            &interp.wire_catalog,
                        )
                        .map_err(|error| format!("ServiceImplementationError: {error}"))?;
                    }
                }
            }
            // Pass 1.5: graft trait default methods onto conforming types (§3.9).
            // Runs after every module is registered so a type can conform to a
            // trait declared in another module, and defaults resolve transitively
            // through supertraits.
            interp.apply_trait_defaults();
            // Seal the Cortex root before any pass can evaluate user AST. Decorator
            // arguments and persistent patch replay happen before top-level code and
            // must never observe an ungoverned interpreter.
            interp.seed_governance();
            // Pass 1.7: verify each policy's `examples:` against the policy itself —
            // allow-examples must be admitted, deny-examples denied (§5.8). A
            // contradictory example is a real spec error, caught at load, not silently
            // ignored.
            load_stage = "policy_verification";
            for env in interp.module_envs.values() {
                for (_, value) in env.locals() {
                    if let Value::Policy(p) = &value {
                        verify_policy_examples(p)
                            .map_err(|e| format!("policy example check: {e}"))?;
                    }
                }
            }
            // Pass 1.8: `[policy] root = "Name"` attaches one project policy
            // program-wide before any user code runs (§5.8). It sits above the
            // sealed Cortex root, so it can only shrink authority. An unknown or
            // ambiguous name is a load error — it used to be read by nothing.
            load_stage = "policy_root";
            if let Some(root) = interp.config.policy_root.clone() {
                let mut found = Vec::new();
                for (module, env) in &interp.module_envs {
                    if let Some(Value::Policy(policy)) = env.get(&root) {
                        if policy.name == root {
                            found.push((module.clone(), policy));
                        }
                    }
                }
                match found.len() {
                    0 => {
                        return Err(format!(
                            "PolicyError: sema.toml [policy] root = \"{root}\" names no policy declared in this project"
                        ))
                    }
                    1 => {
                        let (_, policy) = found.remove(0);
                        interp.policies.push(policy);
                    }
                    _ => {
                        let modules = found
                            .iter()
                            .map(|(module, _)| module.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Err(format!(
                            "PolicyError: sema.toml [policy] root = \"{root}\" is ambiguous: modules {modules} each declare it"
                        ));
                    }
                }
            }
            // Pass 2a: resolve imports so an *imported* decorator (e.g.
            // `from std.cache import memoize`) is in scope when decorators are applied.
            load_stage = "import_resolution";
            // §5.18: the package graph must be acyclic, and resolving imports in
            // dependency order lets a `pub from` re-export chain of any depth
            // bind in a single pass.
            let surfaces: BTreeMap<String, crate::visibility::ModuleSurface> = modules
                .iter()
                .map(|(name, module)| {
                    (
                        name.clone(),
                        if embedded_stdlib.contains(name) {
                            crate::visibility::embedded_surface(name, module)
                        } else {
                            crate::visibility::surface(module)
                        },
                    )
                })
                .collect();
            // A declaration and a module-level assignment of one name would
            // silently replace each other; `sema check` reports the same.
            for (name, surface) in &surfaces {
                if let Some(collision) = surface.collisions.first() {
                    return Err(collision.load_error(name));
                }
            }
            // Install real first-class builtins before either namespace or named imports.
            // Source declarations (including private ones) never appear in `native`.
            for (name, surface) in &surfaces {
                let env = &interp.module_envs[name];
                for (member, signature) in &surface.native {
                    env.declare(member, Value::Builtin(Rc::from(signature.qualified_name())));
                }
            }
            let graph = interp.import_graph(&modules, &module_aliases);
            if let Some(cycle) = crate::visibility::find_import_cycle(&graph) {
                return Err(crate::visibility::import_cycle_error(&cycle));
            }
            let ids = modules
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>();
            let resolve_order = crate::visibility::import_order(&ids, &graph)
                .into_iter()
                .filter_map(|id| modules.iter().find(|(name, _)| *name == id))
                .collect::<Vec<_>>();
            for (name, module) in resolve_order.iter().copied() {
                interp.resolve_imports(name, module, &module_aliases, &surfaces)?;
            }
            // Pass 2b: wrap functions carrying user-defined decorators (§5.53) into
            // decorator chains, now that every function AND imported decorator is bound.
            load_stage = "decorator_application";
            for (name, module) in &modules {
                interp
                    .apply_decorators(name, module)
                    .map_err(|flow| match flow {
                        Flow::Error(error) => format!(
                            "decorator argument failed: {}: {}",
                            error.kind(),
                            error.message()
                        ),
                        _ => "decorator argument attempted control flow".to_string(),
                    })?;
                interp.check_debug_bootstrap()?;
            }
            // Pass 2c: re-resolve imports so a module importing an already-decorated
            // function picks up the decorated value (idempotent for plain names).
            for (name, module) in resolve_order.iter().copied() {
                interp.resolve_imports(name, module, &module_aliases, &surfaces)?;
            }
            // Pass 2d: replay the durable patch ledger (§5.11 `persistent` mode) so
            // persisted self-heal patches are in force before any code runs — the
            // base source + versioned patch overlay. No-op unless `apply = persistent`
            // and a ledger exists.
            load_stage = "persistent_patch_replay";
            interp
                .replay_patches()
                .map_err(|error| format!("persistent patch replay failed: {error}"))?;
            interp.check_debug_bootstrap()?;
            // Effective-code capture happens HERE — after stdlib injection and
            // after persistent patch replay — so the pinned lineage is what the
            // program will actually execute. Base module text keeps its `file`/
            // `stdlib` origin; every verified active patch contributes its own
            // `patch:<id>` entry in ledger order.
            let mut active_patch_ids: Vec<String> = Vec::new();
            let mut patch_overlays: Vec<(String, String, String, Module)> = Vec::new();
            if capture_sources && interp.config.heal_apply.persists() {
                for patch in interp.active_patches()? {
                    let parsed_patch = parser::parse(&patch.source).map_err(|error| {
                        format!(
                            "cannot capture active patch '{}': parse error: {}",
                            patch.id, error.message
                        )
                    })?;
                    let label = format!("{}@{}", patch.module, patch.id);
                    active_patch_ids.push(patch.id.clone());
                    patch_overlays.push((label, patch.id, patch.source, parsed_patch));
                }
            }
            let patch_mode = match interp.config.heal_apply {
                crate::config::HealApply::Staged => PatchMode::Staged,
                crate::config::HealApply::Live => PatchMode::Live,
                crate::config::HealApply::Persistent => PatchMode::Persistent,
            };
            let snapshot_entries = if capture_sources {
                let mut entries = Vec::with_capacity(modules.len() + patch_overlays.len());
                for (name, module) in &modules {
                    let source = interp
                        .sources
                        .get(name)
                        .ok_or_else(|| format!("module {name:?} lost its source before capture"))?;
                    entries.push(SnapshotModule {
                        module_id: name,
                        source,
                        module,
                        origin: if embedded_stdlib.iter().any(|stem| stem == name) {
                            SourceOrigin::Stdlib
                        } else {
                            SourceOrigin::File
                        },
                    });
                }
                for (label, id, source, module) in &patch_overlays {
                    entries.push(SnapshotModule {
                        module_id: label,
                        source,
                        module,
                        origin: SourceOrigin::Patch(id),
                    });
                }
                Some(entries)
            } else {
                None
            };
            let snapshot_request =
                snapshot_entries
                    .as_deref()
                    .map(|modules| SourceSnapshotRequest {
                        modules,
                        embedded_stdlib: &embedded_stdlib,
                        shadowed_stdlib: &shadowed_stdlib,
                        active_patch_ids: &active_patch_ids,
                        patch_mode,
                    });
            load_stage = "run_publication";
            interp.journal.publish(snapshot_request.as_ref())?;
            load_stage = "journal_worker_start";
            interp.journal.enable_async()?;
            drop(snapshot_request);
            drop(snapshot_entries);
            if let Some(hook) = publish_hook.take() {
                load_stage = "post_publication_observer";
                let run_dir = interp
                    .journal
                    .path()
                    .and_then(Path::parent)
                    .ok_or_else(|| "published run journal has no parent directory".to_string())?;
                hook(run_dir)?;
            }
            // Pass 3: run module-level statements in dependency order, binding
            // each module's imports first so an imported module-level binding
            // (`from std.units import k_B`) is bound after its module ran.
            load_stage = "module_top_level";
            for (name, module) in resolve_order.iter().copied() {
                interp.resolve_imports_with(name, module, &module_aliases, &surfaces, true)?;
                interp.run_module_top_level(name, module)?;
                interp.check_debug_bootstrap()?;
            }
            interp.journal.check()?;
            Ok(())
        })();
        if let Err(error) = load_result {
            if error.starts_with("ArgParseHelp:") {
                return Err(error);
            }
            if let Err(evidence_error) = interp.journal.publish_load_failure(load_stage, &error) {
                return Err(format!(
                    "{error}; failed to publish load-failure evidence: {evidence_error}"
                ));
            }
            return Err(error);
        }
        Ok(interp)
    }

    fn register_module(&mut self, module_name: &str, module: &Module) -> Result<(), String> {
        // Certified totality (§3.7, D129): verify every `ensure total` claim
        // before any of this module's defs can be named. Registration is the
        // one door into the interpreter's namespaces, so a def carrying an
        // unverified claim can never execute — and `sema run` rejects exactly
        // what `sema check` rejects (parity).
        let src = self.sources.get(module_name).cloned().unwrap_or_default();
        let mut totality_diags = Vec::new();
        crate::totality::verify_module(module_name, &src, module, &mut totality_diags);
        if let Some(d) = totality_diags.first() {
            return Err(format!("{}:{}:{}: {}", d.file, d.line, d.col, d.message));
        }
        self.totality_verified.insert(module_name.to_string());
        let env = self
            .module_envs
            .get(module_name)
            .cloned()
            .unwrap_or_default();
        let mut module_attaches: Vec<String> = Vec::new();
        for decl in &module.decls {
            match &decl.kind {
                DeclKind::Def(def) => {
                    crate::decorator::inject_targets(def)?;
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                            policies: Vec::new(),
                        })),
                    );
                    // A `@provides("cap")` decorator registers this function as the
                    // unique capability backend (§5.52). Load order is never an
                    // authority-precedence rule.
                    for dec in &def.decorators {
                        if dec.name.as_slice() != ["provides"] {
                            continue;
                        }
                        let cap = match dec.args.as_ref() {
                            Some(args) if args.kwargs.is_empty() => match args.args.as_slice() {
                                [arg] => match &arg.kind {
                                    ExprKind::Lit(Lit::Str(cap)) if !cap.is_empty() => cap.clone(),
                                    _ => return Err(invalid_provider(module_name, &def.name)),
                                },
                                _ => return Err(invalid_provider(module_name, &def.name)),
                            },
                            _ => return Err(invalid_provider(module_name, &def.name)),
                        };
                        if let Some((existing_fn, existing_module)) =
                            self.capability_providers.get(&cap)
                        {
                            return Err(format!(
                                "duplicate @provides(\"{cap}\") registration: {existing_module}.{existing_fn} and {module_name}.{}",
                                def.name
                            ));
                        }
                        self.capability_providers
                            .insert(cap, (def.name.clone(), module_name.to_string()));
                    }
                }
                DeclKind::Agent(agent) => {
                    env.declare(
                        &agent.callable.name,
                        Value::Agent(Rc::new(AgentVal {
                            decl: Rc::new((**agent).clone()),
                            module: module_name.to_string(),
                            dynamic_tools: Vec::new(),
                            policies: Vec::new(),
                            completion: String::new(),
                            envelope_admitted: false,
                            semantic_identity: crate::replay_identity::semantic(
                                self.sources
                                    .get(module_name)
                                    .and_then(|source| {
                                        source.get(
                                            agent.callable.span.start as usize
                                                ..agent.callable.span.end as usize,
                                        )
                                    })
                                    .ok_or_else(|| {
                                        "CircuitError: agent source is unavailable".to_string()
                                    })?,
                            )?,
                        })),
                    );
                }
                DeclKind::Circuit(circuit) => {
                    env.declare(
                        &circuit.callable.name,
                        Value::Circuit(Rc::new(CircuitVal {
                            decl: Rc::new((**circuit).clone()),
                            module: module_name.to_string(),
                        })),
                    );
                }
                DeclKind::Provide(def, lifetime) => {
                    if *lifetime == ProvideLifetime::Singleton {
                        self.singletons
                            .insert(format!("{module_name}::{}", def.name), None);
                    }
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                            policies: Vec::new(),
                        })),
                    );
                }
                DeclKind::Struct(s) => {
                    let reserved = match s.name.as_str() {
                        "LeanCheckResult" => Some("authenticated Lean evidence"),
                        "SmtResult" | "SmtProofObject" => Some("checked SMT evidence"),
                        "CasResult" => Some("immutable external CAS evidence"),
                        _ => None,
                    };
                    if let Some(kind) = reserved {
                        return Err(format!("struct name '{}' is reserved for {kind}", s.name));
                    }
                    self.structs.insert(
                        s.name.clone(),
                        StructInfo {
                            decl: Rc::new((**s).clone()),
                            module: module_name.to_string(),
                        },
                    );
                    env.declare(
                        &s.name,
                        Value::Type(Rc::new(TypeRef::Struct(s.name.clone()))),
                    );
                    // Struct-body `def`s become instance methods.
                    for stmt in &s.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&s.name, d, module_name);
                        }
                    }
                    // Header conformance list `struct X (A, B):` (§3.9).
                    self.record_conformances(&s.name, &s.traits);
                }
                DeclKind::Enum(e) => {
                    self.enums.insert(
                        e.name.clone(),
                        EnumInfo {
                            decl: Rc::new((**e).clone()),
                            module: module_name.to_string(),
                        },
                    );
                    env.declare(&e.name, Value::Type(Rc::new(TypeRef::Enum(e.name.clone()))));
                    // Enum-body `def`s become instance methods (§3.9).
                    for stmt in &e.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&e.name, d, module_name);
                        }
                    }
                    self.record_conformances(&e.name, &e.traits);
                }
                DeclKind::Model { name, args, .. } => {
                    let id = args.args.first().map(|e| expr_str(e)).unwrap_or_default();
                    let role = args
                        .kwargs
                        .iter()
                        .find(|(k, _)| k == "role")
                        .map(|(_, v)| expr_str(v))
                        .unwrap_or_else(|| "generator".into());
                    // Every other kwarg (`rev=`, `quant=`, `calibration=`) is
                    // part of the model's identity and journaled with each
                    // generation routed through `by <name>` (D-4).
                    let identity = args
                        .kwargs
                        .iter()
                        .filter(|(k, _)| k != "role")
                        .map(|(k, v)| (k.clone(), expr_str(v)))
                        .collect();
                    env.declare(
                        name,
                        Value::Model(Rc::new(ModelVal {
                            name: name.clone(),
                            id,
                            role,
                            identity,
                            config: RefCell::new(None),
                        })),
                    );
                }
                DeclKind::Operator(op) => {
                    let left = op
                        .params
                        .get(0)
                        .and_then(|p| p.ty.as_ref())
                        .map(type_last_name)
                        .unwrap_or_default();
                    let right = op
                        .params
                        .get(1)
                        .and_then(|p| p.ty.as_ref())
                        .map(type_last_name)
                        .unwrap_or_default();
                    self.operators.push(OperatorInfo {
                        op: op.op.clone(),
                        function: Rc::new(FnVal {
                            // Adapt once, retaining a stable definition for VM
                            // caching and the same contract surface for assure.
                            def: Rc::new(FnDef {
                                span: decl.span,
                                decorators: Vec::new(),
                                type_params: Vec::new(),
                                pub_: false,
                                simulate: op.simulate,
                                stream: false,
                                mut_: false,
                                name: format!("operator{}", op.op),
                                params: op.params.clone(),
                                ret: op.ret.clone(),
                                effects: op.effects.clone(),
                                by: op.by.clone(),
                                from: None,
                                body: op.body.clone(),
                                sig_only: false,
                            }),
                            module: module_name.to_string(),
                            captured: None,
                            policies: Vec::new(),
                        }),
                        left,
                        right,
                    });
                }
                DeclKind::Bridge(b) => {
                    let source =
                        crate::bridge_source::snapshot_bridge_decl(&self.root, module_name, b)?;
                    let bridge_key = format!("{module_name}::{}", b.name);
                    if self
                        .bridges
                        .insert(
                            bridge_key,
                            BridgeInfo {
                                decl: Rc::new((**b).clone()),
                                module: module_name.to_string(),
                                source,
                            },
                        )
                        .is_some()
                    {
                        return Err(format!(
                            "DefinitionError: duplicate bridge {} in module {module_name}",
                            b.name
                        ));
                    }
                    env.declare(
                        &b.name,
                        Value::Bridge(Rc::new(BridgeVal {
                            name: b.name.clone(),
                            module: module_name.to_string(),
                        })),
                    );
                }
                DeclKind::Suite(s) => {
                    self.register_suite(module_name, &env, s)?;
                }
                DeclKind::Trait(t) => {
                    // Traits are types; register the name so annotations resolve.
                    env.declare(
                        &t.name,
                        Value::Type(Rc::new(TypeRef::Struct(t.name.clone()))),
                    );
                    // Collect the trait's methods (required sigs + default bodies)
                    // and supertraits for conformance + default grafting (§3.9).
                    let methods: Vec<Rc<FnDef>> = t
                        .body
                        .iter()
                        .filter_map(|stmt| match &stmt.kind {
                            StmtKind::Def(d) => Some(Rc::new((**d).clone())),
                            _ => None,
                        })
                        .collect();
                    let supertraits = t.on.clone().unwrap_or_default();
                    self.traits.insert(
                        t.name.clone(),
                        TraitInfo {
                            supertraits,
                            methods,
                            laws: crate::trait_law::declared(&t.body),
                            module: module_name.to_string(),
                        },
                    );
                }
                DeclKind::Equation(eq) => {
                    let rc = Rc::new((**eq).clone());
                    self.push_equation(module_name, rc.clone());
                    env.declare(&eq.name, Value::Equation(rc));
                }
                DeclKind::Impl(imp) => {
                    // `impl [Trait for] Type: def ...` — register instance methods.
                    let ty = type_last_name(&imp.for_type);
                    for stmt in &imp.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&ty, d, module_name);
                        }
                    }
                    // `impl Trait for Type:` records conformance so the trait's
                    // defaults (and its supertraits') graft onto `Type` (§3.9).
                    if let Some(tn) = &imp.trait_name {
                        self.record_conformances(&ty, std::slice::from_ref(tn));
                    }
                }
                // A `theorem` is a static proof obligation, not a runtime
                // binding: it has no value, so unlike `equation` it declares no
                // callable. `sema check` elaborates it to Lean instead.
                // `policy attach Name` is one of the four documented attachment
                // points. It used to sit in this do-nothing arm, so the policy
                // was declared, attached, and enforced nothing - a forbidden
                // effect ran and wrote its file. Collected here and resolved
                // after the loop, because the attach may precede the `policy`
                // declaration it names.
                DeclKind::PolicyAttach { name } => module_attaches.push(name.clone()),
                DeclKind::Theorem(_)
                | DeclKind::Import { .. }
                | DeclKind::Assure { .. }
                | DeclKind::Test { .. }
                | DeclKind::Stmt(_) => {}
            }
        }
        // `policy attach P` confines this module (§5.8): every callable it
        // defines runs under P (pushed per call, like a decorator on each
        // declaration), and so do its top-level statements.
        for name in module_attaches {
            match env.get(&name) {
                Some(Value::Policy(policy)) => self
                    .module_policies
                    .entry(module_name.to_string())
                    .or_default()
                    .push(policy),
                Some(_) => {
                    return Err(format!(
                        "`policy attach {name}` in module '{module_name}' names something that is not a policy"
                    ));
                }
                None => {
                    return Err(format!(
                        "`policy attach {name}` in module '{module_name}' names no known policy"
                    ));
                }
            }
        }
        self.module_envs.insert(module_name.to_string(), env);
        Ok(())
    }

    pub(crate) fn register_method(&mut self, ty: &str, def: &FnDef, module_name: &str) {
        self.methods.entry(ty.to_string()).or_default().insert(
            def.name.clone(),
            (Rc::new(def.clone()), module_name.to_string()),
        );
    }

    /// Record that `ty` conforms to each trait in `traits` (de-duplicated).
    fn record_conformances(&mut self, ty: &str, traits: &[String]) {
        let entry = self.conformances.entry(ty.to_string()).or_default();
        for t in traits {
            if !entry.contains(t) {
                entry.push(t.clone());
            }
        }
    }

    /// Graft trait default methods onto every conforming type (§3.9). For each
    /// type and each trait it conforms to — transitively through supertraits —
    /// register any default (provided) method the type does not already define.
    /// A type's own method always wins; the nearest trait in the walk wins among
    /// defaults. Idempotent, so re-running is safe.
    fn apply_trait_defaults(&mut self) {
        let types: Vec<String> = self.conformances.keys().cloned().collect();
        for ty in types {
            // Breadth-first over the conformance set + supertraits.
            let mut seen: Vec<String> = Vec::new();
            let mut queue: Vec<String> = self.conformances.get(&ty).cloned().unwrap_or_default();
            while let Some(tname) = queue.pop() {
                if seen.contains(&tname) {
                    continue;
                }
                seen.push(tname.clone());
                let Some(tinfo) = self.traits.get(&tname) else {
                    continue;
                };
                for sup in &tinfo.supertraits {
                    if !seen.contains(sup) {
                        queue.push(sup.clone());
                    }
                }
                // Snapshot the defaults + module before mutating self.methods.
                let module = tinfo.module.clone();
                let defaults: Vec<Rc<FnDef>> = tinfo.defaults().cloned().collect();
                for def in defaults {
                    let already = self
                        .methods
                        .get(&ty)
                        .map(|m| m.contains_key(&def.name))
                        .unwrap_or(false);
                    if !already {
                        self.methods
                            .entry(ty.clone())
                            .or_default()
                            .insert(def.name.clone(), (def, module.clone()));
                    }
                }
            }
        }
    }

    fn register_suite(
        &mut self,
        module_name: &str,
        env: &Env,
        s: &SuiteDecl,
    ) -> Result<(), String> {
        self.suites.insert(
            s.name.clone(),
            SuiteInfo {
                decl: Rc::new(s.clone()),
                module: module_name.to_string(),
            },
        );
        if s.kw == SuiteKind::Service {
            let service = crate::service::build_service_info(s, &self.wire_catalog)
                .map_err(|error| format!("ServiceDefinitionError: {error}"))?;
            if self.services.insert(s.name.clone(), service).is_some() {
                return Err(format!(
                    "ServiceDefinitionError: duplicate service `{}`",
                    s.name
                ));
            }
        }
        // A monitor `on <fn>` binds a monitor to that function's output.
        if s.kw == SuiteKind::Monitor {
            self.monitor_suites.insert(
                format!("{module_name}::{}", s.name),
                SuiteInfo {
                    decl: Rc::new(s.clone()),
                    module: module_name.to_string(),
                },
            );
        }
        // Collectors buffer tapped values (§5.16); protocols are state machines
        // (§5.12) — build their runtime state at registration.
        if s.kw == SuiteKind::Collector {
            self.register_collector(s, module_name);
        }
        if s.kw == SuiteKind::Protocol {
            self.register_protocol(s);
        }
        let value = if s.kw == SuiteKind::Policy {
            Value::Policy(Rc::new(parse_policy(s)))
        } else {
            Value::Suite(Rc::new(SuiteVal {
                kw: s.kw,
                name: s.name.clone(),
                module: module_name.to_string(),
            }))
        };
        env.declare(&s.name, value);
        // Policy-embedded named functions (e.g. `redact_phi`) are also exports.
        if s.kw == SuiteKind::Policy {
            for stmt in &s.body {
                if let StmtKind::Def(def) = &stmt.kind {
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                            policies: Vec::new(),
                        })),
                    );
                }
            }
        }
        Ok(())
    }

    fn resolve_imports(
        &mut self,
        module_name: &str,
        module: &Module,
        module_aliases: &BTreeMap<String, String>,
        surfaces: &BTreeMap<String, crate::visibility::ModuleSurface>,
    ) -> Result<(), String> {
        self.resolve_imports_with(module_name, module, module_aliases, surfaces, false)
    }

    /// Bind a module's imports. Before the imported modules' top levels have
    /// run (`top_level_ran == false`) their module-level bindings do not exist
    /// yet and are skipped; pass 3 binds them.
    fn resolve_imports_with(
        &mut self,
        module_name: &str,
        module: &Module,
        module_aliases: &BTreeMap<String, String>,
        surfaces: &BTreeMap<String, crate::visibility::ModuleSurface>,
        top_level_ran: bool,
    ) -> Result<(), String> {
        let env = self
            .module_envs
            .get(module_name)
            .cloned()
            .unwrap_or_default();
        for decl in &module.decls {
            let DeclKind::Import {
                module: path,
                names,
                alias,
                membrane,
                ..
            } = &decl.kind
            else {
                continue;
            };
            let leaf = path.last().cloned().unwrap_or_default();
            let qualified = path.join(".");
            let source_mod = self.import_source(path, module_aliases);
            // Foreign and builtin namespaces retain module-handle dispatch.
            if membrane.is_foreign() {
                let bind = alias.clone().unwrap_or_else(|| leaf.clone());
                env.declare(&bind, Value::Module(Rc::from(leaf.as_str())));
                continue;
            }
            // A plain import of a loaded Sema module exposes its current exports
            // as a namespace. Pass 2c refreshes decorated function values.
            if names.is_none() {
                let bind = alias.clone().unwrap_or_else(|| leaf.clone());
                if let Some(source) = self.module_envs.get(&source_mod) {
                    // Only the public surface is reachable through a namespace
                    // handle: §5.18 gives no syntax for naming a private member,
                    // so a private name is simply absent from the handle.
                    let surface = surfaces.get(&source_mod);
                    let fields = source
                        .locals()
                        .into_iter()
                        .filter(|(name, _)| surface.is_none_or(|surface| !surface.is_private(name)))
                        .collect();
                    env.declare(
                        &bind,
                        Value::Struct(Rc::new(StructVal {
                            ty: format!("module<{source_mod}>"),
                            fields: RefCell::new(fields),
                        })),
                    );
                } else if native_import(path, false) {
                    // A single-segment import of a real ambient namespace (`io`,
                    // `csv`, …) binds a namespace handle. Anything else fell into
                    // this arm too, so `import nonexistent_module` bound a phantom
                    // module that only failed - if ever - at the call site.
                    env.declare(&bind, Value::Module(Rc::from(leaf.as_str())));
                } else {
                    return Err(format!(
                        "unresolved import '{qualified}' in module '{module_name}'"
                    ));
                }
                continue;
            }
            let Some(names) = names else { continue };
            let src_env = self.module_envs.get(&source_mod).cloned().ok_or_else(|| {
                format!("unresolved import '{qualified}' in module '{module_name}'")
            })?;
            for (n, a) in names {
                let bind = a.clone().unwrap_or_else(|| n.clone());
                // A name that exists but is not `pub` is a visibility mistake;
                // a name that does not exist is a typo. §5.18 requires the two
                // to be distinguishable, so they get distinct errors.
                if surfaces
                    .get(&source_mod)
                    .is_some_and(|surface| surface.is_private(n))
                {
                    return Err(format!(
                        "{} (imported by '{module_name}')",
                        crate::visibility::private_import_error(n, &source_mod)
                    ));
                }
                let Some(value) = src_env.get(n) else {
                    // A module-level binding exists once its module's top level
                    // has run; pass 3 binds it then (`top_level_ran`).
                    if !top_level_ran
                        && surfaces
                            .get(&source_mod)
                            .is_some_and(|surface| surface.bindings.contains(n))
                    {
                        continue;
                    }
                    return Err(format!(
                        "module '{qualified}' has no exported name '{n}' (imported by '{module_name}')"
                    ));
                };
                env.declare(&bind, value);
            }
        }
        Ok(())
    }

    /// Resolve an import path to the id of a loaded module: `std.x` and bare
    /// stems resolve by leaf, the project package name is the import root, and
    /// an installed package resolves through its alias table.
    fn import_source(&self, path: &[String], module_aliases: &BTreeMap<String, String>) -> String {
        import_identity(path, &self.pkg, module_aliases)
    }

    /// Sema-to-Sema import edges among loaded modules (§5.18). Membrane imports
    /// leave the package graph, and an unresolved target is reported by
    /// `resolve_imports`, so neither contributes an edge.
    fn import_graph(
        &self,
        modules: &[(String, Module)],
        module_aliases: &BTreeMap<String, String>,
    ) -> crate::visibility::ImportGraph {
        modules
            .iter()
            .map(|(name, module)| {
                let edges = module
                    .decls
                    .iter()
                    .filter_map(|decl| match &decl.kind {
                        DeclKind::Import {
                            module: path,
                            membrane,
                            ..
                        } if !membrane.is_foreign() => {
                            Some(self.import_source(path, module_aliases))
                        }
                        _ => None,
                    })
                    .filter(|target| target != name && self.module_envs.contains_key(target))
                    .collect();
                (name.clone(), edges)
            })
            .collect()
    }

    fn run_module_top_level(&mut self, module_name: &str, module: &Module) -> Result<(), String> {
        let ctx = self.ctx(module_name);
        // Always-on top-level frame (§3.5): row `*` (top-level declares none) so
        // the row check is a no-op, but the sealed root policy + taint watermark
        // still apply to module-level statements.
        self.effect_stack.push(vec!["*".to_string()]);
        let policies_before = self.policies.len();
        if let Some(attached) = self.module_policies.get(module_name) {
            self.policies.extend(attached.iter().cloned());
        }
        self.effect_scope_stack
            .push(vec![("*".to_string(), Vec::new())]);
        self.frame_taint.push(false);
        let mut outcome = Ok(());
        for decl in &module.decls {
            if let DeclKind::Stmt(stmt) = &decl.kind {
                // Every module-level statement runs. Filtering to Assign|Expr
                // meant a module-level `if` or `for` parsed, checked clean and
                // never executed - and because a neighbouring plain assignment
                // did run, module-level code appeared to work right up until it
                // grew a conditional.
                if let Err(Flow::Error(e)) = self.exec_stmt(&ctx, stmt) {
                    outcome = Err(format!("{}: {} [{}]", e.kind(), e.message(), module_name));
                    break;
                }
            }
        }
        self.policies.truncate(policies_before);
        self.frame_taint.pop();
        self.effect_stack.pop();
        self.effect_scope_stack.pop();
        outcome?;
        // Persist any top-level bindings created during execution.
        self.module_envs.insert(module_name.to_string(), ctx.env);
        Ok(())
    }
}

/// Build a PolicyVal from a `policy` suite body: allow/forbid effect lists with
/// `except` tails, flattened from both inline and block forms, plus the
/// `justification` quoted in denials. Pure AST→value, so the static checker
/// reuses it to verify `examples:` (§5.8). The clause vocabulary itself
/// (`deny`/`where`/`budget`/unknown words are errors) is `crate::clauses`.
pub(crate) fn parse_policy(s: &SuiteDecl) -> PolicyVal {
    let mut allow = Vec::new();
    let mut forbid = Vec::new();
    let mut examples_allow = Vec::new();
    let mut examples_deny = Vec::new();
    let mut justification = None;
    for stmt in &s.body {
        collect_policy_rule(&stmt.kind, &mut allow, &mut forbid);
        // An `examples:` block holds nested `allow:`/`deny:` example operations
        // the policy must admit / deny — collected here and verified at load.
        if let StmtKind::Directive {
            name,
            body: Some(body),
            ..
        } = &stmt.kind
        {
            if name == &Directive::Examples {
                for inner in body {
                    collect_examples(&inner.kind, &mut examples_allow, &mut examples_deny);
                }
            }
        }
        if let StmtKind::Directive {
            name: Directive::Justification,
            args,
            ..
        } = &stmt.kind
        {
            if let [Expr {
                kind: ExprKind::Lit(Lit::Str(text)),
                ..
            }] = args.as_slice()
            {
                justification = Some(text.clone());
            }
        }
    }
    for pat in allow.iter_mut().chain(forbid.iter_mut()) {
        pat.path = crate::governor::canonical_effect(&pat.path);
    }
    PolicyVal {
        name: s.name.clone(),
        allow,
        forbid,
        examples_allow,
        examples_deny,
        justification,
    }
}

/// Collect `examples:` operations: `allow:` / `deny:` bodies of effect calls.
fn collect_examples(kind: &StmtKind, allow: &mut Vec<EffectPat>, deny: &mut Vec<EffectPat>) {
    let StmtKind::Directive {
        name,
        body: Some(body),
        ..
    } = kind
    else {
        return;
    };
    let target = match name {
        Directive::Allow => &mut *allow,
        Directive::Deny => &mut *deny,
        _ => return,
    };
    for st in body {
        if let StmtKind::Expr(e) = &st.kind {
            for item in effect_list(e) {
                if let Some(p) = effect_pat(item) {
                    target.push(p);
                }
            }
        }
    }
}

/// Whether a policy admits an effect instance (capability path + optional
/// endpoint args) — the same verdict `check_effects`/`check_endpoint` enforce at
/// runtime, reused to verify `examples:` at load time (§5.8).
pub(crate) fn policy_admits(policy: &PolicyVal, pat: &EffectPat) -> bool {
    let scope = pat.args.first().map(String::as_str);
    for f in &policy.forbid {
        if f.path != pat.path {
            continue;
        }
        if f.args.is_empty() && f.excepts.is_empty() {
            return false;
        }
        if scope.is_some_and(|actual| {
            f.args
                .iter()
                .any(|declared| crate::calls::scope_matches(&pat.path, declared, actual))
                || f.args.is_empty()
                    && !f.excepts.is_empty()
                    && !f
                        .excepts
                        .iter()
                        .any(|except| crate::calls::scope_matches(&pat.path, except, actual))
        }) {
            return false;
        }
    }
    if !policy.allow.is_empty() && !policy.allow.iter().any(|a| a.path == pat.path) {
        return false;
    }
    let unscoped_allow = policy
        .allow
        .iter()
        .any(|a| a.path == pat.path && a.args.is_empty());
    let scoped_allows = policy
        .allow
        .iter()
        .filter(|a| a.path == pat.path && !a.args.is_empty())
        .collect::<Vec<_>>();
    if !unscoped_allow
        && !scoped_allows.is_empty()
        && !scope.is_some_and(|actual| {
            scoped_allows.iter().any(|allow| {
                allow
                    .args
                    .iter()
                    .any(|declared| crate::calls::scope_matches(&pat.path, declared, actual))
            })
        })
    {
        return false;
    }
    true
}

/// Verify a policy's `examples:` — allow-examples must be admitted, deny-examples
/// denied. Returns a human-readable error on the first contradiction (§5.8).
pub(crate) fn verify_policy_examples(policy: &PolicyVal) -> Result<(), String> {
    // Only direct-effect examples are verifiable here; function-call examples
    // (e.g. `allow: write_book(...)`) need effect inference on the callee and are
    // left for a later pass rather than falsely flagged.
    for ex in &policy.examples_allow {
        if is_effect_path(&ex.path) && !policy_admits(policy, ex) {
            return Err(format!(
                "policy {} example claims `allow: {}` but the policy denies it",
                policy.name, ex.path
            ));
        }
    }
    for ex in &policy.examples_deny {
        if is_effect_path(&ex.path) && policy_admits(policy, ex) {
            return Err(format!(
                "policy {} example claims `deny: {}` but the policy admits it",
                policy.name, ex.path
            ));
        }
    }
    Ok(())
}

fn collect_policy_rule(kind: &StmtKind, allow: &mut Vec<EffectPat>, forbid: &mut Vec<EffectPat>) {
    let StmtKind::Directive {
        name,
        args,
        kwargs,
        body,
    } = kind
    else {
        return;
    };
    let target = match name {
        Directive::Allow => allow,
        Directive::Forbid => forbid,
        _ => return,
    };
    // A malformed rule is a `ClauseError` at check and load
    // (`crate::clauses` reports `policy_rule`'s errors); only well-formed
    // rows ever reach the governor.
    target.extend(policy_rule(args, kwargs, body.as_deref()).0);
}

/// One `allow`/`forbid` rule of a policy: the inline form (`allow fs.read("a/**"),
/// env.read`), the block form (`allow:` / `forbid cap:` followed by rows, each a
/// single effect or a comma list), or the parser-synthesized `effect_item`
/// row. The shape is closed (D152): a row is a dotted effect path, optionally
/// scoped by string literals (or an event type name: `event.emit(Alert)`),
/// and the only option is `except` (scopes or instances of the row's effect).
/// Returns the patterns of the well-formed rows and every shape error; the
/// single authority for both the loader and `crate::clauses`.
pub(crate) fn policy_rule(
    args: &[Expr],
    kwargs: &[(String, Expr)],
    body: Option<&[Stmt]>,
) -> (Vec<EffectPat>, Vec<(sema_core::span::Span, String)>) {
    let mut pats = Vec::new();
    let mut errors = Vec::new();
    let row = |e: &Expr,
               kwargs: &[(String, Expr)],
               pats: &mut Vec<EffectPat>,
               errors: &mut Vec<(sema_core::span::Span, String)>| {
        match rule_pat(e, kwargs) {
            Ok(pat) => pats.push(pat),
            Err(error) => errors.push(error),
        }
    };
    for a in args {
        // `forbid cap:` — the `cap`/`caps` marker opens a block of rows.
        if matches!(&a.kind, ExprKind::Name(n) if n == "cap" || n == "caps") {
            if body.is_none() {
                errors.push((
                    a.span,
                    "`cap` opens a block of effect rows: `forbid cap:`".to_string(),
                ));
            }
            continue;
        }
        row(a, kwargs, &mut pats, &mut errors);
    }
    for st in body.unwrap_or_default() {
        match &st.kind {
            StmtKind::Expr(e) => {
                for item in effect_list(e) {
                    row(item, kwargs, &mut pats, &mut errors);
                }
            }
            StmtKind::Directive {
                name: Directive::EffectItem,
                args,
                kwargs: row_kwargs,
                body: None,
            } => {
                for a in args {
                    row(a, row_kwargs, &mut pats, &mut errors);
                }
            }
            _ => errors.push((
                st.span,
                "a policy rule block holds effect rows only (`fs.read(\"data/**\")`, `code.exec, proc.spawn`, `net.connect except \"h:443\"`)".to_string(),
            )),
        }
    }
    (pats, errors)
}

pub(crate) const POLICY_WHERE: &str = "policy `where` predicates are not supported: the governor decides on the effect path and its endpoint/path scope only — express the restriction as a scoped effect (`fs.write(\"out/**\")`) or drop the predicate";

/// One policy rule row: `fs.read`, `fs.read("a/**", "b/**")`, with the row's
/// `except` scopes.
fn rule_pat(
    e: &Expr,
    kwargs: &[(String, Expr)],
) -> Result<EffectPat, (sema_core::span::Span, String)> {
    let shape = || {
        (
            e.span,
            "a policy rule row is an effect path, optionally scoped by string literals: `fs.write(\"out/**\")`, `code.exec`".to_string(),
        )
    };
    let (path, args) = match &e.kind {
        ExprKind::Call { func, args } if args.kwargs.is_empty() => {
            let path = dotted(func).ok_or_else(shape)?;
            let scopes = args
                .args
                .iter()
                .map(rule_scope)
                .collect::<Option<Vec<_>>>()
                .ok_or_else(shape)?;
            (path, scopes)
        }
        ExprKind::Attr { .. } | ExprKind::Name(_) => (dotted(e).ok_or_else(shape)?, Vec::new()),
        _ => return Err(shape()),
    };
    let mut excepts = Vec::new();
    for (key, value) in kwargs {
        match key.as_str() {
            "except" => {
                let items = match &value.kind {
                    ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().collect(),
                    _ => vec![value],
                };
                for item in items {
                    excepts.push(except_scope(&path, item)?);
                }
            }
            "where" => return Err((value.span, POLICY_WHERE.to_string())),
            // An inline effect row is reported by `crate::clauses` for every
            // suite clause alike.
            "!" => {}
            other => {
                return Err((
                    value.span,
                    format!("a policy rule has no `{other}=` option; scope the effect instead (`fs.write(\"out/**\")`) — the only option is `except`"),
                ))
            }
        }
    }
    Ok(EffectPat {
        path,
        args,
        excepts,
    })
}

/// A rule scope: a string literal, or an event type name (`event.emit(Alert)`).
fn rule_scope(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Lit(Lit::Str(s)) => Some(s.clone()),
        ExprKind::Name(n) => Some(n.clone()),
        _ => None,
    }
}

/// One `except` item: a bare scope abbreviating an instance of the row's
/// effect, or that instance itself (`net.connect("h:443")`).
fn except_scope(path: &str, e: &Expr) -> Result<String, (sema_core::span::Span, String)> {
    if let Some(scope) = rule_scope(e) {
        return Ok(scope);
    }
    if let ExprKind::Call { func, args } = &e.kind {
        if dotted(func).as_deref() == Some(path) && args.kwargs.is_empty() {
            if let [only] = args.args.as_slice() {
                if let Some(scope) = rule_scope(only) {
                    return Ok(scope);
                }
            }
        }
    }
    Err((
        e.span,
        format!("an `except` item is a scope string or an instance of the row's effect (`{path}(\"…\")`)"),
    ))
}

/// A block-form policy row: a single effect, or a comma list
/// (`code.exec, proc.spawn`) that parses as a tuple. Returns the individual
/// effect expressions.
fn effect_list(e: &Expr) -> Vec<&Expr> {
    match &e.kind {
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().collect(),
        _ => vec![e],
    }
}

fn effect_pat(e: &Expr) -> Option<EffectPat> {
    let (path, args) = effect_path_and_args(e)?;
    Some(EffectPat {
        path,
        args,
        excepts: Vec::new(),
    })
}

/// `fs.read("a/**")` -> ("fs.read", ["a/**"]); `net.connect` -> ("net.connect", []).
fn effect_path_and_args(e: &Expr) -> Option<(String, Vec<String>)> {
    match &e.kind {
        ExprKind::Call { func, args } => {
            let (path, _) = effect_path_and_args(func)?;
            let strs = args.args.iter().map(expr_str).collect();
            Some((path, strs))
        }
        ExprKind::Attr { .. } | ExprKind::Name(_) => Some((dotted(e)?, Vec::new())),
        _ => None,
    }
}

fn dotted(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { obj, name } => Some(format!("{}.{}", dotted(obj)?, name)),
        _ => None,
    }
}

fn expr_str(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Lit(Lit::Str(s)) => s.clone(),
        ExprKind::Lit(Lit::Int(i)) => i.to_string(),
        ExprKind::Lit(Lit::BigInt(i)) => i.clone(),
        ExprKind::Lit(Lit::Float(f)) => f.to_string(),
        ExprKind::Name(n) => n.clone(),
        ExprKind::Attr { .. } => dotted(e).unwrap_or_default(),
        _ => String::new(),
    }
}

#[cfg(test)]
thread_local! {
    static SOURCE_FIX_HOOK: RefCell<Option<Box<dyn FnMut(&str)>>> = RefCell::new(None);
}
#[cfg(test)]
fn source_fix_hook(stage: &str) {
    SOURCE_FIX_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(stage);
        }
    });
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod source_fix_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("sema.toml"), "").unwrap();
        let root = fs::canonicalize(root).unwrap();
        let path = root.join("src/main.sema");
        fs::write(&path, "original   \n").unwrap();
        (temporary, root, path)
    }

    #[test]
    fn concurrent_save_is_not_overwritten_by_fix_publication() {
        let (_temporary, root, path) = fixture();
        let edited = path.clone();
        SOURCE_FIX_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |stage| {
                if stage == "before_publish" {
                    fs::write(&edited, "new editor contents\n").unwrap();
                }
            }))
        });
        let result = replace_static_source(&root, &path, "original   \n", "original\n");
        SOURCE_FIX_HOOK.with(|hook| hook.borrow_mut().take());
        assert!(result.is_err(), "a concurrent save must refuse publication");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new editor contents\n");
    }

    #[test]
    fn changed_parent_never_redirects_fix_publication() {
        let (temporary, root, path) = fixture();
        let outside = temporary.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("main.sema"), "outside editor contents\n").unwrap();
        let redirected = outside.clone();
        let project = root.clone();
        SOURCE_FIX_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |stage| {
                if stage != "before_publish" {
                    return;
                }
                for entry in fs::read_dir(project.join("src")).unwrap().flatten() {
                    if entry.file_name() != "main.sema" && entry.file_type().unwrap().is_file() {
                        fs::copy(entry.path(), redirected.join(entry.file_name())).unwrap();
                    }
                }
                fs::rename(project.join("src"), project.join("moved")).unwrap();
                symlink(&redirected, project.join("src")).unwrap();
            }))
        });
        assert!(replace_static_source(&root, &path, "original   \n", "original\n").is_err());
        SOURCE_FIX_HOOK.with(|hook| hook.borrow_mut().take());
        assert_eq!(
            fs::read_to_string(outside.join("main.sema")).unwrap(),
            "outside editor contents\n"
        );
    }

    #[test]
    fn original_inode_retains_late_editor_writes_and_permissions() {
        use std::io::{Seek, SeekFrom, Write};
        use std::os::unix::fs::PermissionsExt;
        let (_temporary, root, path) = fixture();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let mut editor = fs::OpenOptions::new().write(true).open(&path).unwrap();
        SOURCE_FIX_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |stage| {
                if stage == "after_publish" {
                    editor.set_len(0).unwrap();
                    editor.seek(SeekFrom::Start(0)).unwrap();
                    editor.write_all(b"late editor contents\n").unwrap();
                }
            }))
        });
        let recovery = replace_static_source(&root, &path, "original   \n", "original\n").unwrap();
        SOURCE_FIX_HOOK.with(|hook| hook.borrow_mut().take());
        assert_eq!(fs::read_to_string(&path).unwrap(), "original\n");
        assert_eq!(
            fs::read_to_string(recovery).unwrap(),
            "late editor contents\n"
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(
            fs::metadata(root.join(".sema"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[cfg(test)]
mod session_transport_tests {
    use super::*;

    #[test]
    fn oversized_worker_cause_is_bounded_and_preserves_usage_and_close() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
        fs::write(
            root.join("src/main.sema"),
            r#"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "\"ok\""
model backend = model("backend")
agent worker(input: str) -> str by backend:
    sem "Return ok"
    budget model_calls=1
def fail(input: str) -> float !{model.invoke}:
    value = worker(input)
    return float("x" * 1048577)
"#,
        )
        .unwrap();
        let mut session = Session::load(root).unwrap();
        let input = crate::json::try_to_durable_json(&Value::str("one")).unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.call_json_within("main", "fail", &input, crate::budget::BudgetSpec::default())
        }))
        .expect("worker language errors must not unwind");
        assert_eq!(outcome.model_calls, 1);
        assert_eq!(outcome.agent_calls, 1);
        assert!(outcome.total_tokens > 0);
        let (diagnostic, cause) = outcome.result.unwrap_err();
        assert!(diagnostic.starts_with("ValueError:"));
        assert!(diagnostic.len() > 1048576);
        let cause = cause.into_value();
        let Value::Error(error) = &cause else {
            panic!("typed transport error required")
        };
        assert_eq!(error.kind, "TransportError");
        assert!(error.message.len() < 2048);
        let encoded = crate::json::try_to_durable_json(&cause).unwrap();
        assert!(encoded.len() < 4096);
        session.close().unwrap();
        #[cfg(not(feature = "no-journal"))]
        {
            let runs = fs::read_dir(root.join(".sema/runs")).unwrap();
            let journals = runs
                .map(|entry| {
                    fs::read_to_string(entry.unwrap().path().join("journal.jsonl")).unwrap()
                })
                .collect::<Vec<_>>();
            assert!(journals.iter().any(|journal| journal.lines().any(|line| {
                line.contains("\"kind\":\"run.end\"") && line.contains("\"outcome\":\"error\"")
            })));
        }
    }
}

#[cfg(test)]
mod installed_reentry_tests {
    use super::*;

    #[test]
    fn installed_reentry_preserves_supplied_ast_and_resolves_transitive_aliases() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        fs::create_dir_all(root.join("src")).unwrap();
        crate::journal::create_new_private_directory(&root.join(".sema")).unwrap();
        fs::create_dir_all(root.join(".sema/packages/outer/src/deep")).unwrap();
        fs::create_dir_all(root.join(".sema/packages/inner/src/deep")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            "def main() -> int !{}:\n    return 0\n",
        )
        .unwrap();
        fs::write(
            root.join(".sema/packages/outer/src/deep/api.sema"),
            "from inner.value import value\npub def answer() -> int !{}:\n    return value()\n",
        )
        .unwrap();
        fs::write(
            root.join(".sema/packages/inner/src/deep/value.sema"),
            "pub def value() -> int !{}:\n    return 40\n",
        )
        .unwrap();
        let supplied =
            "from outer.api import answer\ndef main() -> int !{}:\n    return answer() + 2\n";
        let parsed = vec![(
            "main".into(),
            supplied.into(),
            parser::parse(supplied).unwrap(),
        )];
        let mut interp = Interp::build_from_modules(root, "fixture", parsed).unwrap();
        let ctx = interp.ctx("main");
        let main = interp.module_envs["main"].get("main").unwrap();
        let result = interp
            .call_value(
                &ctx,
                &main,
                Vec::new(),
                Vec::new(),
                sema_core::span::Span::dummy(),
            )
            .unwrap();
        assert_eq!(result.display(), "42");
    }
}
