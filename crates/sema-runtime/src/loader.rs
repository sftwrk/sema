//! Project loader + program entry. Discovers `src/*.sema` under a project
//! root, parses every module, registers all declarations into one `Interp`,
//! wires imports across module scopes, runs module-level statements, then calls
//! `main()` in `main.sema`.
//!
//! Module identity is the file stem (`domain`, `reconcile`, `main`); the
//! package name is the project directory with `-` mapped to `_`, matching the
//! `from <pkg>.<module> import ...` convention in the corpus.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::parser;

use crate::engine::MockEngine;
use crate::env::Env;
use crate::errors::Flow;
use crate::interp::*;
use crate::journal::Journal;
use crate::value::*;

pub struct RunOutcome {
    pub project: String,
    pub journal_path: PathBuf,
    pub main_result: Value,
}

/// Load and run a project directory, executing `main()`.
pub fn run_project(root: &Path) -> Result<RunOutcome, String> {
    run_project_impl(Interp::load(root)?)
}

/// A loaded project kept alive for repeated calls — the embedding API used by
/// the in-process language bridges (INTEROP.md §4/§5). Loading runs module-level
/// statements once (so a top-level index/model is built a single time), then
/// `call` invokes exported functions across many host calls.
pub struct Session {
    interp: Interp,
}

#[derive(Debug)]
pub struct SessionCall {
    pub value_json: String,
    pub model_calls: i64,
    pub total_tokens: i64,
}

impl Session {
    pub fn load(root: &Path) -> Result<Session, String> {
        Ok(Session {
            interp: Interp::load(root)?,
        })
    }

    /// Call an exported Sema function `module.func(arg)` where `arg` and the
    /// return value are strings (JSON is carried as a string across the
    /// boundary, so no internal value types are exposed to the host language).
    pub fn call_str(&mut self, module: &str, func: &str, arg: &str) -> Result<String, String> {
        let env = self
            .interp
            .module_envs
            .get(module)
            .cloned()
            .ok_or_else(|| format!("no module '{module}'"))?;
        let f = env
            .get(func)
            .ok_or_else(|| format!("no function '{func}' in module '{module}'"))?;
        let ctx = self.interp.ctx(module);
        match self.interp.call_value(
            &ctx,
            &f,
            vec![Value::str(arg)],
            Vec::new(),
            sema_core::span::Span::dummy(),
        ) {
            Ok(v) => Ok(v.display()),
            Err(Flow::Error(e)) => Err(format!("{}: {}", e.kind(), e.message())),
            Err(_) => Ok(String::new()),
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
        let env = self
            .interp
            .module_envs
            .get(module)
            .cloned()
            .ok_or_else(|| format!("no module '{module}'"))?;
        let callable = env
            .get(func)
            .ok_or_else(|| format!("no function '{func}' in module '{module}'"))?;
        let mut input = crate::json::parse(input_json)?;
        let param_type = match &callable {
            Value::Agent(agent) => agent
                .decl
                .callable
                .params
                .first()
                .and_then(|param| param.ty.as_ref()),
            Value::Fn(function) => function
                .def
                .params
                .first()
                .and_then(|param| param.ty.as_ref()),
            _ => None,
        };
        if let Some(ty) = param_type {
            input = self.interp.coerce_to_type(input, ty);
        }
        let usage = Interp::new_usage_acc();
        self.interp.meter_stack.push(usage.clone());
        let ctx = self.interp.ctx(module);
        let result = self.interp.call_value(
            &ctx,
            &callable,
            vec![input],
            Vec::new(),
            sema_core::span::Span::dummy(),
        );
        self.interp.meter_stack.pop();
        let fields = usage.fields.borrow();
        let model_calls = fields
            .get("total_calls")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        let total_tokens = fields
            .get("total_tokens")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        match result {
            Ok(value) => Ok(SessionCall {
                value_json: crate::json::to_json(&value),
                model_calls,
                total_tokens,
            }),
            Err(Flow::Error(error)) => Err(format!("{}: {}", error.kind(), error.message())),
            Err(_) => Err("isolated call terminated with non-local control flow".to_string()),
        }
    }
}

/// Run a project with the bytecode VM explicitly on or off (bypassing the
/// `SEMA_VM` env var) — used by parity tests to prove both paths agree.
pub fn run_project_vm(root: &Path, use_vm: bool) -> Result<RunOutcome, String> {
    let mut interp = Interp::load(root)?;
    interp.use_vm = use_vm;
    run_project_impl(interp)
}

fn run_project_impl(mut interp: Interp) -> Result<RunOutcome, String> {
    let main_env = interp
        .module_envs
        .get("main")
        .cloned()
        .ok_or_else(|| "no main.sema module found in the project".to_string())?;
    let main_fn = main_env
        .get("main")
        .ok_or_else(|| "no main() function found in main.sema".to_string())?;
    let ctx = interp.ctx("main");
    let result = match interp.call_value(
        &ctx,
        &main_fn,
        Vec::new(),
        Vec::new(),
        sema_core::span::Span::dummy(),
    ) {
        Ok(v) => v,
        Err(Flow::Error(e)) => {
            // An uncaught error emits the reflected repair packet (§5.48) — the
            // same trace a program gets from the `trace` keyword — to stderr, so
            // both a human and an LLM have interfaces + docs + frames to self-fix.
            interp.capture_error(&e);
            interp.journal.run_end(&format!("error: {}", e.kind()));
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
    interp.journal.run_end("ok");
    Ok(RunOutcome {
        project: interp.pkg.clone(),
        journal_path: interp.journal.path.clone(),
        main_result: result,
    })
}

/// Collect every `*.sema` file under `dir` (recursively) as `(stem, path)`.
/// Subfolders are PHYSICAL grouping only — the module id is the file stem, so
/// imports (`from <pkg>.<stem>`) are location-independent. Callers dedup stems.
fn collect_sema_files(dir: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_sema_files(&path, out)?;
        } else if path.extension().map(|e| e == "sema").unwrap_or(false) {
            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
            out.push((stem, path));
        }
    }
    Ok(())
}

/// Discover project modules as `(stem, path)`: `src/` recursively, plus `tests/`
/// when `include_tests` (check/assure run test modules; a plain `run` does not).
/// Module ids are file stems, globally unique — a collision is a loud error.
pub(crate) fn discover_project_modules(
    root: &Path,
    include_tests: bool,
) -> Result<Vec<(String, PathBuf)>, String> {
    let src_dir = root.join("src");
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    collect_sema_files(&src_dir, &mut files)
        .map_err(|e| format!("cannot read {}: {e}", src_dir.display()))?;
    if include_tests {
        let tests_dir = root.join("tests");
        if tests_dir.is_dir() {
            collect_sema_files(&tests_dir, &mut files)
                .map_err(|e| format!("cannot read {}: {e}", tests_dir.display()))?;
        }
    }
    // Deterministic, location-independent load order: sort by stem (the module
    // id) so subfolder grouping never changes module/test order — parity with
    // the previous flat `paths.sort()` and with `run`'s `files.sort()`.
    files.sort();
    // A duplicate stem makes `from <pkg>.<stem>` ambiguous — fail loudly.
    let mut seen: std::collections::BTreeMap<String, PathBuf> = std::collections::BTreeMap::new();
    for (stem, path) in &files {
        if let Some(prev) = seen.insert(stem.clone(), path.clone()) {
            return Err(format!(
                "duplicate module '{stem}': {} and {} — module ids are file stems, globally unique across src/ subfolders{}",
                prev.display(),
                path.display(),
                if include_tests { " and tests/" } else { "" }
            ));
        }
    }
    Ok(files)
}

impl Interp {
    /// Construct an interpreter and load every module of a project.
    pub fn load(root: &Path) -> Result<Interp, String> {
        let pkg = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("app")
            .replace('-', "_");
        let mut files = discover_project_modules(root, false)?;
        // Installed Sema packages (§5.46): modules under `.sema/packages/*/src/`
        // are loaded so `from <pkg>.<module> import ...` resolves. Project src
        // wins on a name clash (loaded last below via de-dup by stem).
        let mut pkg_files: Vec<(String, PathBuf)> = Vec::new();
        let pkgs_dir = root.join(".sema/packages");
        if let Ok(pkgs) = std::fs::read_dir(&pkgs_dir) {
            for pkg_entry in pkgs.flatten() {
                let pkg_src = pkg_entry.path().join("src");
                if let Ok(mods) = std::fs::read_dir(&pkg_src) {
                    for m in mods.flatten() {
                        let path = m.path();
                        if path.extension().map(|e| e == "sema").unwrap_or(false) {
                            let stem = path.file_stem().unwrap().to_string_lossy().to_string();
                            pkg_files.push((stem, path));
                        }
                    }
                }
            }
        }
        // Package modules first; a project module with the same stem overrides.
        for (stem, path) in pkg_files {
            if !files.iter().any(|(s, _)| s == &stem) {
                files.push((stem, path));
            }
        }
        files.sort();

        // Read + parse every module from disk, then build from them. Splitting
        // parse from build lets tools (e.g. `sema assure` mutation testing) build
        // an interpreter from mutated in-memory ASTs without touching the disk.
        let mut parsed: Vec<(String, String, Module)> = Vec::new();
        for (name, path) in &files {
            let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            let module = parser::parse(&src).map_err(|e| {
                let map = sema_core::span::SourceMap::new(&src);
                let (line, col) = map.locate(e.span.start);
                format!(
                    "{}:{}:{}: parse error: {}",
                    path.display(),
                    line,
                    col,
                    e.message
                )
            })?;
            parsed.push((name.clone(), src, module));
        }
        Interp::build_from_modules(root, &pkg, parsed)
    }

    /// Build an interpreter from already-parsed modules (LANGUAGE §5.36). Shared
    /// by `load` (from disk) and by tools that mutate ASTs in memory.
    pub(crate) fn build_from_modules(
        root: &Path,
        pkg: &str,
        parsed: Vec<(String, String, Module)>,
    ) -> Result<Interp, String> {
        let pkg = pkg.to_string();
        // Load project config + smart defaults (§5.38); missing file ⇒ defaults.
        let config = crate::config::Config::load(root);

        let mut interp = Interp {
            root: root.to_path_buf(),
            pkg,
            sources: BTreeMap::new(),
            module_envs: BTreeMap::new(),
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            suites: BTreeMap::new(),
            traits: BTreeMap::new(),
            conformances: BTreeMap::new(),
            bridges: BTreeMap::new(),
            operators: Vec::new(),
            monitors: BTreeMap::new(),
            monitor_state: BTreeMap::new(),
            collectors: BTreeMap::new(),
            protocols: BTreeMap::new(),
            equations: Vec::new(),
            methods: BTreeMap::new(),
            journal: Journal::new(root),
            engine: MockEngine::new(config.seed),
            config,
            // Strict mode surfaces recoverable degradations as errors (§5.40).
            strict: std::env::var("SEMA_STRICT").ok().as_deref() == Some("1"),
            policies: Vec::new(),
            effect_stack: Vec::new(),
            effect_scope_stack: Vec::new(),
            pipelines: Vec::new(),
            di_cache: BTreeMap::new(),
            template_sink: None,
            active_container: None,
            depth: 0,
            permissive: true,
            meter_stack: Vec::new(),
            budget_stack: Vec::new(),
            memory: BTreeMap::new(),
            db_conn: None,
            // Opt-in bytecode VM: `SEMA_VM=1` runs compilable functions on the
            // VM. Default off — the tree-walker is the reference until proven.
            use_vm: std::env::var("SEMA_VM").ok().as_deref() == Some("1"),
            chunks: std::collections::HashMap::new(),
            mcp_sessions: Vec::new(),
            real: crate::realmodel::RealBackend::new(),
            py: None,
            bridge_loaded: std::collections::BTreeSet::new(),
            js: None,
            c_libs: BTreeMap::new(),
            last_error: None,
            dbg: None,
            contract_depth: 0,
            capability_providers: BTreeMap::new(),
            active_providers: std::collections::BTreeSet::new(),
            sealed_policies: 0,
            root_admin: false,
            root_approval: Vec::new(),
            root_denied_commands: Vec::new(),
            policy_endpoint: None,
            frame_taint: Vec::new(),
            root_allow_net: false,
            root_allow_fs_write: false,
            next_task_id: 1,
            circuit_stack: Vec::new(),
            current_spawn_depth: 0,
            current_work_parent: None,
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

        // Inject the embedded Sema standard library (§stdlib): parse each `std.*`
        // module and prepend it, unless a user module of the same stem shadows it.
        // Stdlib modules register first so project modules override on a clash.
        let user_stems: std::collections::BTreeSet<&str> =
            parsed.iter().map(|(n, _, _)| n.as_str()).collect();
        let mut all_parsed: Vec<(String, String, Module)> = Vec::new();
        for (stem, src) in crate::stdlib::STDLIB {
            if user_stems.contains(stem) {
                continue;
            }
            let module = parser::parse(src)
                .map_err(|e| format!("stdlib module '{stem}': parse error: {}", e.message))?;
            all_parsed.push((stem.to_string(), src.to_string(), module));
        }
        all_parsed.extend(parsed);
        let parsed = all_parsed;

        // Register the pre-parsed modules.
        let mut modules: Vec<(String, Module)> = Vec::new();
        for (name, src, module) in parsed {
            interp.sources.insert(name.clone(), src);
            interp.module_envs.insert(name.clone(), Env::new());
            modules.push((name, module));
        }

        // Pass 1: register declarations and bind own-module names.
        for (name, module) in &modules {
            interp.register_module(name, module);
        }
        // Pass 1.5: graft trait default methods onto conforming types (§3.9).
        // Runs after every module is registered so a type can conform to a
        // trait declared in another module, and defaults resolve transitively
        // through supertraits.
        interp.apply_trait_defaults();
        // Pass 1.7: verify each policy's `examples:` against the policy itself —
        // allow-examples must be admitted, deny-examples denied (§5.8). A
        // contradictory example is a real spec error, caught at load, not silently
        // ignored.
        for env in interp.module_envs.values() {
            for (_, value) in env.locals() {
                if let Value::Policy(p) = &value {
                    verify_policy_examples(p).map_err(|e| format!("policy example check: {e}"))?;
                }
            }
        }
        // Pass 2a: resolve imports so an *imported* decorator (e.g.
        // `from std.cache import memoize`) is in scope when decorators are applied.
        for (name, module) in &modules {
            interp.resolve_imports(name, module)?;
        }
        // Pass 2b: wrap functions carrying user-defined decorators (§5.53) into
        // decorator chains, now that every function AND imported decorator is bound.
        for (name, module) in &modules {
            interp.apply_decorators(name, module);
        }
        // Pass 2c: re-resolve imports so a module importing an already-decorated
        // function picks up the decorated value (idempotent for plain names).
        for (name, module) in &modules {
            interp.resolve_imports(name, module)?;
        }
        // Pass 2d: replay the durable patch ledger (§5.11 `persistent` mode) so
        // persisted self-heal patches are in force before any code runs — the
        // base source + versioned patch overlay. No-op unless `apply = persistent`
        // and a ledger exists.
        interp.replay_patches();
        // Seed the sealed Cortex root policy (governor.rs) BEFORE any top-level
        // statement runs, so module-level code is governed and cannot widen past it.
        interp.seed_governance();
        // Pass 3: run module-level statements.
        for (name, module) in &modules {
            interp.run_module_top_level(name, module)?;
        }
        Ok(interp)
    }

    fn register_module(&mut self, module_name: &str, module: &Module) {
        let env = self
            .module_envs
            .get(module_name)
            .cloned()
            .unwrap_or_default();
        for decl in &module.decls {
            match &decl.kind {
                DeclKind::Def(def) => {
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                        })),
                    );
                    // A `@provides("cap")` decorator registers this function as the
                    // capability's backend (§5.52), overriding the default seam.
                    for dec in &def.decorators {
                        if dec.name.last().map(|s| s == "provides").unwrap_or(false) {
                            if let Some(cap) =
                                dec.args.as_ref().and_then(|a| a.args.first()).and_then(
                                    |e| match &e.kind {
                                        sema_core::ast::ExprKind::Lit(
                                            sema_core::ast::Lit::Str(s),
                                        ) => Some(s.clone()),
                                        _ => None,
                                    },
                                )
                            {
                                self.capability_providers
                                    .insert(cap, (def.name.clone(), module_name.to_string()));
                            }
                        }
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
                            validated: true,
                            semantic_source: String::new(),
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
                DeclKind::Provide(def) => {
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                        })),
                    );
                }
                DeclKind::Struct(s) => {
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
                            variants: e.variants.iter().map(|v| v.name.clone()).collect(),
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
                DeclKind::Model { name, args } => {
                    let id = args.args.first().map(|e| expr_str(e)).unwrap_or_default();
                    let role = args
                        .kwargs
                        .iter()
                        .find(|(k, _)| k == "role")
                        .map(|(_, v)| expr_str(v))
                        .unwrap_or_else(|| "generator".into());
                    env.declare(
                        name,
                        Value::Model(Rc::new(ModelVal {
                            name: name.clone(),
                            id,
                            role,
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
                        decl: Rc::new((**op).clone()),
                        module: module_name.to_string(),
                        left,
                        right,
                    });
                }
                DeclKind::Bridge(b) => {
                    self.bridges.insert(
                        b.name.clone(),
                        BridgeInfo {
                            decl: Rc::new((**b).clone()),
                            module: module_name.to_string(),
                        },
                    );
                    env.declare(
                        &b.name,
                        Value::Bridge(Rc::new(BridgeVal {
                            name: b.name.clone(),
                            module: module_name.to_string(),
                        })),
                    );
                }
                DeclKind::Suite(s) => {
                    self.register_suite(module_name, &env, s);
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
                            module: module_name.to_string(),
                        },
                    );
                }
                DeclKind::Equation(eq) => {
                    let rc = Rc::new((**eq).clone());
                    self.equations.push(rc.clone());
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
                DeclKind::Import { .. }
                | DeclKind::Assure { .. }
                | DeclKind::PolicyAttach { .. }
                | DeclKind::Test { .. }
                | DeclKind::Stmt(_) => {}
            }
        }
        self.module_envs.insert(module_name.to_string(), env);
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

    fn register_suite(&mut self, module_name: &str, env: &Env, s: &SuiteDecl) {
        self.suites.insert(
            s.name.clone(),
            SuiteInfo {
                decl: Rc::new(s.clone()),
                module: module_name.to_string(),
            },
        );
        // A monitor `on <fn>` binds a monitor to that function's output.
        if s.kw == "monitor" {
            if let Some(on) = &s.on {
                let target = on.last().cloned().unwrap_or_default();
                self.monitors
                    .entry(target)
                    .or_default()
                    .push(s.name.clone());
            }
        }
        // Collectors buffer tapped values (§5.16); protocols are state machines
        // (§5.12) — build their runtime state at registration.
        if s.kw == "collector" {
            self.register_collector(s, module_name);
        }
        if s.kw == "protocol" {
            self.register_protocol(s);
        }
        let value = if s.kw == "policy" {
            Value::Policy(Rc::new(parse_policy(s)))
        } else {
            Value::Suite(Rc::new(SuiteVal {
                kw: s.kw.clone(),
                name: s.name.clone(),
                module: module_name.to_string(),
            }))
        };
        env.declare(&s.name, value);
        // Policy-embedded named functions (e.g. `redact_phi`) are also exports.
        if s.kw == "policy" {
            for stmt in &s.body {
                if let StmtKind::Def(def) = &stmt.kind {
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module_name.to_string(),
                            captured: None,
                        })),
                    );
                }
            }
        }
    }

    fn resolve_imports(&mut self, module_name: &str, module: &Module) -> Result<(), String> {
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
            let source_mod = path.last().cloned().unwrap_or_default();
            // `import math [as m]` / `native import x.y.z as a`: bind the (aliased)
            // name to a handle for the *source* module, so members dispatch to it
            // (e.g. `import math as m` → `m.sqrt` runs math, §5.35).
            if !membrane.is_empty() || names.is_none() {
                let bind = alias.clone().unwrap_or_else(|| source_mod.clone());
                env.declare(&bind, Value::Module(Rc::from(source_mod.as_str())));
                continue;
            }
            let Some(names) = names else { continue };
            let src_env = match self.module_envs.get(&source_mod) {
                Some(e) => e.clone(),
                None => {
                    // Unknown sibling module: skip (native/std packages).
                    continue;
                }
            };
            for (n, a) in names {
                let bind = a.clone().unwrap_or_else(|| n.clone());
                if let Some(v) = src_env.get(n) {
                    env.declare(&bind, v);
                }
            }
        }
        Ok(())
    }

    fn run_module_top_level(&mut self, module_name: &str, module: &Module) -> Result<(), String> {
        let ctx = self.ctx(module_name);
        // Always-on top-level frame (§3.5): row `*` (top-level declares none) so
        // the row check is a no-op, but the sealed root policy + taint watermark
        // still apply to module-level statements.
        self.effect_stack.push(vec!["*".to_string()]);
        self.effect_scope_stack
            .push(vec![("*".to_string(), Vec::new())]);
        self.frame_taint.push(false);
        for decl in &module.decls {
            if let DeclKind::Stmt(stmt) = &decl.kind {
                if let StmtKind::Assign { .. } | StmtKind::Expr(_) = &stmt.kind {
                    if let Err(Flow::Error(e)) = self.exec_stmt(&ctx, stmt) {
                        return Err(format!("{}: {} [{}]", e.kind(), e.message(), module_name));
                    }
                }
            }
        }
        self.frame_taint.pop();
        self.effect_stack.pop();
        self.effect_scope_stack.pop();
        // Persist any top-level bindings created during execution.
        self.module_envs.insert(module_name.to_string(), ctx.env);
        Ok(())
    }
}

/// Build a PolicyVal from a `policy` suite body: allow/forbid effect lists with
/// `except`/`where` tails, flattened from both inline and block forms.
fn parse_policy(s: &SuiteDecl) -> PolicyVal {
    let mut allow = Vec::new();
    let mut forbid = Vec::new();
    let mut examples_allow = Vec::new();
    let mut examples_deny = Vec::new();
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
            if name == "examples" {
                for inner in body {
                    collect_examples(&inner.kind, &mut examples_allow, &mut examples_deny);
                }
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
    let target = match name.as_str() {
        "allow" => &mut *allow,
        "deny" => &mut *deny,
        _ => return,
    };
    for st in body {
        if let StmtKind::Expr(e) = &st.kind {
            for item in effect_list(e) {
                if let Some(p) = effect_pat(item, &[]) {
                    target.push(p);
                }
            }
        }
    }
}

/// The effect namespaces a policy governs (§3.6) — an example whose outer call is
/// one of these is a *direct effect* we can verify against the policy; anything
/// else (a call to a user function) needs effect inference and is skipped.
fn is_effect_path(path: &str) -> bool {
    let ns = path.split('.').next().unwrap_or("");
    matches!(
        ns,
        "fs" | "net"
            | "code"
            | "proc"
            | "observe"
            | "memory"
            | "event"
            | "env"
            | "config"
            | "package"
            | "ui"
            | "model"
            | "db"
            | "policy"
            | "clock"
            | "random"
            | "ffi"
            | "human"
    )
}

/// Whether a policy admits an effect instance (capability path + optional
/// endpoint args) — the same verdict `check_effects`/`check_endpoint` enforce at
/// runtime, reused to verify `examples:` at load time (§5.8).
pub(crate) fn policy_admits(policy: &PolicyVal, pat: &EffectPat) -> bool {
    // Capability-level: forbidden (no excepts) or outside a non-empty allow set.
    let mut scoped_forbid = false;
    for f in &policy.forbid {
        if f.path == pat.path {
            if f.excepts.is_empty() {
                return false;
            }
            scoped_forbid = true;
        }
    }
    if !scoped_forbid
        && !policy.allow.is_empty()
        && !policy.allow.iter().any(|a| a.path == pat.path)
    {
        return false;
    }
    // Endpoint-level (net.connect with a host arg): mirror check_endpoint.
    if pat.path == "net.connect" {
        if let Some(host) = pat.args.first() {
            for f in &policy.forbid {
                if f.path == "net.connect"
                    && !f.excepts.is_empty()
                    && !f.excepts.iter().any(|e| e == host)
                {
                    return false;
                }
            }
            let scoped: Vec<&EffectPat> = policy
                .allow
                .iter()
                .filter(|a| a.path == "net.connect" && !a.args.is_empty())
                .collect();
            if !scoped.is_empty() && !scoped.iter().any(|a| a.args.iter().any(|x| x == host)) {
                return false;
            }
        }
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
    match name.as_str() {
        "allow" | "forbid" => {
            let target = if name == "allow" {
                &mut *allow
            } else {
                &mut *forbid
            };
            // Inline: `allow eff, eff [except ..]` (skip the `cap`/`caps` marker
            // in `forbid cap:` — the real effects are in the block).
            for a in args {
                if matches!(&a.kind, ExprKind::Name(n) if n == "cap" || n == "caps") {
                    continue;
                }
                if let Some(p) = effect_pat(a, kwargs) {
                    target.push(p);
                }
            }
            // Block form: each rule is an expression statement (`net.connect("h")`,
            // `code.exec`, or a comma list `code.exec, proc.spawn`), or the legacy
            // `effect_item` directive. Previously only the latter was collected, so
            // block-form policies silently had empty allow/forbid lists (§5.8).
            if let Some(body) = body {
                for st in body {
                    match &st.kind {
                        StmtKind::Expr(e) => {
                            for item in effect_list(e) {
                                if let Some(p) = effect_pat(item, kwargs) {
                                    target.push(p);
                                }
                            }
                        }
                        StmtKind::Directive {
                            name: inner,
                            args,
                            kwargs,
                            ..
                        } if inner == "effect_item" => {
                            for a in args {
                                if let Some(p) = effect_pat(a, kwargs) {
                                    target.push(p);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

/// A block-form policy rule line: a single effect, or a comma list
/// (`code.exec, proc.spawn`) that parses as a tuple. Returns the individual
/// effect expressions.
fn effect_list(e: &Expr) -> Vec<&Expr> {
    match &e.kind {
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().collect(),
        _ => vec![e],
    }
}

fn effect_pat(e: &Expr, kwargs: &[(String, Expr)]) -> Option<EffectPat> {
    let (path, args) = effect_path_and_args(e)?;
    let excepts = kwargs
        .iter()
        .find(|(k, _)| k == "except")
        .map(|(_, v)| string_items(v))
        .unwrap_or_default();
    Some(EffectPat {
        path,
        args,
        excepts,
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

fn string_items(e: &Expr) -> Vec<String> {
    match &e.kind {
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().map(expr_str).collect(),
        _ => vec![expr_str(e)],
    }
}

fn expr_str(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Lit(Lit::Str(s)) => s.clone(),
        ExprKind::Lit(Lit::Int(i)) => i.to_string(),
        ExprKind::Lit(Lit::Float(f)) => f.to_string(),
        ExprKind::Name(n) => n.clone(),
        ExprKind::Attr { .. } => dotted(e).unwrap_or_default(),
        _ => String::new(),
    }
}
