//! Static checks that don't require execution: parse errors, duplicate
//! top-level definitions, and imports that reference a name a sibling module
//! doesn't export. Undefined *call* targets are not flagged here — they surface
//! as loud runtime NameErrors (there is no permissive stub fallback).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sema_core::ast::*;
use sema_core::parser;
use sema_core::span::{SourceMap, Span};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

pub struct Diagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub severity: Severity,
    pub message: String,
}

impl Diagnostic {
    pub(crate) fn new(file: &str, src: &str, span: Span, message: String) -> Diagnostic {
        Diagnostic::at(file, src, span, Severity::Error, message)
    }
    fn warn(file: &str, src: &str, span: Span, message: String) -> Diagnostic {
        Diagnostic::at(file, src, span, Severity::Warning, message)
    }
    fn at(file: &str, src: &str, span: Span, severity: Severity, message: String) -> Diagnostic {
        let (line, col) = SourceMap::new(src).locate(span.start);
        Diagnostic {
            file: file.to_string(),
            line,
            col,
            severity,
            message,
        }
    }
}

/// Check a single file: parse errors + duplicate top-level definitions.
pub fn check_file(path: &Path) -> Vec<Diagnostic> {
    let file = path.display().to_string();
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            return vec![Diagnostic {
                file,
                line: 0,
                col: 0,
                severity: Severity::Error,
                message: format!("read error: {e}"),
            }];
        }
    };
    let module = match parser::parse(&src) {
        Ok(m) => m,
        Err(e) => {
            return vec![Diagnostic::new(
                &file,
                &src,
                e.span,
                format!("parse error: {}", e.message),
            )];
        }
    };
    let mut diags = Vec::new();
    duplicate_defs(&file, &src, &module, &mut diags);
    let grade = module_grade(&file, &src, &module, Grade::Bronze, &mut diags);
    effect_rows(&file, &src, &module, grade, &mut diags);
    agentic_declarations(&file, &src, &module, grade, &mut diags);
    contract_positions(&file, &src, &module, &mut diags);
    decorator_contracts(&file, &src, &module, &mut diags);
    policy_examples(&file, &src, &module, &mut diags);
    effect_row_typos(&file, &src, &module, &mut diags);
    unrecognized_directives(&file, &src, &module, &mut diags);
    crate::totality::verify_module(&file, &src, &module, &mut diags);
    // Single-file view: check conformance/bounds against what this file can see
    // (no cross-module traits), so unknown-name warnings are suppressed.
    let mods = [&module];
    let traits = gather_traits(&mods);
    let provided = gather_provided(&mods);
    conformance(&file, &src, &module, &traits, &provided, false, &mut diags);
    diags
}

/// Check a whole project: per-file checks plus cross-module import resolution.
pub fn check_project(root: &Path) -> Result<Vec<Diagnostic>, String> {
    let canonical_root = crate::loader::canonical_project_root(root)?;
    let root = canonical_root.as_path();
    let mut modules: Vec<(String, String, String, Module)> = Vec::new(); // (module, file, src, ast)
    let mut diags = Vec::new();
    let manifest_grade = manifest_grade(root)?;

    let discovered = crate::loader::discover_project_modules(root, true)?;
    for (name, path) in &discovered {
        let file = path.display().to_string();
        let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        match parser::parse(&src) {
            Ok(module) => {
                duplicate_defs(&file, &src, &module, &mut diags);
                let grade = module_grade(&file, &src, &module, manifest_grade, &mut diags);
                effect_rows(&file, &src, &module, grade, &mut diags);
                agentic_declarations(&file, &src, &module, grade, &mut diags);
                contract_positions(&file, &src, &module, &mut diags);
                decorator_contracts(&file, &src, &module, &mut diags);
                policy_examples(&file, &src, &module, &mut diags);
                effect_row_typos(&file, &src, &module, &mut diags);
                unrecognized_directives(&file, &src, &module, &mut diags);
                crate::totality::verify_module(&file, &src, &module, &mut diags);
                modules.push((name.clone(), file, src, module));
            }
            Err(e) => diags.push(Diagnostic::new(
                &file,
                &src,
                e.span,
                format!("parse error: {}", e.message),
            )),
        }
    }

    // Trait/conformance checking has the full project in view (§3.9): a trait
    // in one module can be implemented by a type in another. Gather the global
    // trait registry + per-type provided methods once, then check each module.
    let all_mods: Vec<&Module> = modules.iter().map(|(_, _, _, m)| m).collect();
    let traits = gather_traits(&all_mods);
    let provided = gather_provided(&all_mods);
    for (_, file, src, module) in &modules {
        conformance(file, src, module, &traits, &provided, true, &mut diags);
    }

    // Static type checking (§3.1): conservative, whole-project — call arity,
    // struct fields, and literal/return base mismatches, only where certain.
    // Findings come back per module (same order) so each maps to its own file.
    let per_module = crate::typecheck::check(&all_mods);
    for ((_, file, src, _), findings) in modules.iter().zip(per_module) {
        for (span, msg) in findings {
            diags.push(Diagnostic::new(file, src, span, msg));
        }
    }

    provider_collisions(&modules, &mut diags);

    // Exported names per module.
    let mut exports: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, _, _, module) in &modules {
        exports.insert(name.clone(), top_level_names(module));
    }
    let project_package = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app")
        .replace('-', "_");
    let mut short_candidates = BTreeMap::<String, Vec<String>>::new();
    for name in exports.keys().filter(|name| name.contains('.')) {
        if let Some(stem) = name.rsplit('.').next() {
            short_candidates
                .entry(stem.to_string())
                .or_default()
                .push(name.clone());
        }
    }
    let short_aliases = short_candidates
        .into_iter()
        .filter_map(|(stem, candidates)| {
            if candidates.len() == 1 && !exports.contains_key(&stem) {
                Some((stem, candidates[0].clone()))
            } else {
                None
            }
        })
        .collect::<BTreeMap<_, _>>();

    // Import resolution.
    for (_, file, src, module) in &modules {
        for decl in &module.decls {
            let DeclKind::Import {
                module: path,
                names,
                membrane,
                ..
            } = &decl.kind
            else {
                continue;
            };
            if !membrane.is_empty() {
                continue; // native/ported packages are external
            }
            let Some(names) = names else { continue };
            let qualified = if path.first().map(String::as_str) == Some(project_package.as_str()) {
                path[1..].join(".")
            } else {
                path.join(".")
            };
            let source_mod = if exports.contains_key(&qualified) {
                qualified
            } else if let Some(target) = short_aliases.get(&qualified) {
                target.clone()
            } else {
                path.last().cloned().unwrap_or_default()
            };
            // Only check imports that target a sibling module in this project.
            let Some(exported) = exports.get(&source_mod) else {
                continue;
            };
            for (n, _) in names {
                if !exported.contains(n) {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        decl.span,
                        format!("`{n}` is not exported by module `{source_mod}`"),
                    ));
                }
            }
        }
    }
    Ok(diags)
}

fn contract_positions(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    visit_decorated_defs(module, &mut |def, _| {
        check_callable_contract_positions(&def.name, &def.params, &def.body, file, src, diags);
        if def.from.is_some() && (def.simulate || def.by.is_some()) {
            diags.push(Diagnostic::new(
                file,
                src,
                def.span,
                format!(
                    "`{}` cannot combine a foreign `from` implementation with `simulate`/`by`",
                    def.name
                ),
            ));
        }
        if def.simulate || def.by.is_some() || def.from.is_some() {
            let kind = if def.from.is_some() {
                "ported def"
            } else {
                "simulate def"
            };
            check_declarative_body(kind, &def.name, &def.body, file, src, diags);
        }
    });
    for declaration in &module.decls {
        match &declaration.kind {
            DeclKind::Operator(operator) => {
                check_callable_contract_positions(
                    &format!("operator {}", operator.op),
                    &operator.params,
                    &operator.body,
                    file,
                    src,
                    diags,
                );
                if operator.simulate || operator.by.is_some() {
                    check_declarative_body(
                        "simulate operator",
                        &operator.op,
                        &operator.body,
                        file,
                        src,
                        diags,
                    );
                }
            }
            DeclKind::Bridge(bridge) => {
                check_bridge_exposed_bodies(&bridge.items, file, src, diags)
            }
            DeclKind::Test { name, body } => {
                check_nonboundary_requires(&format!("test {name:?}"), body, file, src, diags)
            }
            DeclKind::Stmt(statement) => check_nonboundary_requires(
                "module statement",
                std::slice::from_ref(statement),
                file,
                src,
                diags,
            ),
            _ => {}
        }
    }
}

fn check_bridge_exposed_bodies(body: &[Stmt], file: &str, src: &str, diags: &mut Vec<Diagnostic>) {
    for statement in body {
        match &statement.kind {
            StmtKind::Def(def) => check_bridge_exposed_def(def, file, src, diags),
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "expose" => {
                for statement in body {
                    if let StmtKind::Def(def) = &statement.kind {
                        check_bridge_exposed_def(def, file, src, diags);
                    }
                }
            }
            _ => {}
        }
    }
}

fn check_bridge_exposed_def(def: &FnDef, file: &str, src: &str, diags: &mut Vec<Diagnostic>) {
    if def.simulate || def.by.is_some() || def.from.is_some() {
        diags.push(Diagnostic::new(
            file,
            src,
            def.span,
            format!(
                "bridge expose `{}` cannot declare a second `simulate`/`by`/`from` implementation",
                def.name
            ),
        ));
    }
    check_declarative_body("bridge expose", &def.name, &def.body, file, src, diags);
}

fn check_declarative_body(
    kind: &str,
    name: &str,
    body: &[Stmt],
    file: &str,
    src: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let preamble_len = callable_signature_preamble_len(body);
    if is_lone_pass_callable_placeholder(body) {
        return;
    }
    for (index, statement) in body.iter().enumerate().skip(preamble_len) {
        let message = if index > preamble_len
            && matches!(
                statement.kind,
                StmtKind::Require(_)
                    | StmtKind::Ensure(_)
                    | StmtKind::Check(_)
                    | StmtKind::Sem { .. }
                    | StmtKind::Directive { .. }
            ) {
            format!(
                "declarative clause in `{kind} {name}` follows executable code and would be ignored; move it before the executable statement"
            )
        } else if matches!(statement.kind, StmtKind::Pass) {
            format!("`pass` in `{kind} {name}` is only valid as the lone signature placeholder")
        } else {
            format!(
                "executable statement in `{kind} {name}` is invalid; its body is declarative and the implementation is external"
            )
        };
        diags.push(Diagnostic::new(file, src, statement.span, message));
    }
}

fn check_callable_contract_positions(
    owner: &str,
    params: &[Param],
    body: &[Stmt],
    file: &str,
    src: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let signature = callable_signature_preamble(body);
    let executable = &body[signature.len()..];
    check_midbody_requires(owner, executable, file, src, diags);
    let result_is_special = signature.iter().any(|statement| {
        matches!(
            statement.kind,
            StmtKind::Require(_) | StmtKind::Ensure(_) | StmtKind::Check(_)
        )
    });
    if !result_is_special {
        return;
    }
    for parameter in params.iter().filter(|parameter| parameter.name == "result") {
        diags.push(Diagnostic::new(
            file,
            src,
            parameter.span,
            format!(
                "`result` in `{owner}` is reserved by its signature contract; rename this parameter"
            ),
        ));
    }
    let mut bindings = Vec::new();
    collect_result_bindings(executable, &mut bindings);
    for span in bindings {
        diags.push(Diagnostic::new(
            file,
            src,
            span,
            format!(
                "`result` in `{owner}` is reserved by its signature contract; rename this local binding"
            ),
        ));
    }
}

fn collect_result_bindings(body: &[Stmt], bindings: &mut Vec<Span>) {
    for statement in body {
        match &statement.kind {
            StmtKind::Assign { target, .. } if target_binds_result(target) => {
                bindings.push(statement.span)
            }
            StmtKind::If { arms, else_ } => {
                for (_, arm) in arms {
                    collect_result_bindings(arm, bindings);
                }
                if let Some(else_) = else_ {
                    collect_result_bindings(else_, bindings);
                }
            }
            StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
                collect_result_bindings(body, bindings)
            }
            StmtKind::For { pattern, body, .. } => {
                if pattern_binds_result(pattern) {
                    bindings.push(statement.span);
                }
                collect_result_bindings(body, bindings);
            }
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    if pattern_binds_result(&arm.pattern) {
                        bindings.push(arm.span);
                    }
                    collect_result_bindings(&arm.body, bindings);
                }
            }
            StmtKind::With { head, body } => {
                let binds = match head {
                    WithHead::Bind { name, .. } => {
                        name.first().is_some_and(|name| name == "result")
                    }
                    WithHead::Expr { as_, .. } => as_.as_deref() == Some("result"),
                    WithHead::Policy(_) => false,
                };
                if binds {
                    bindings.push(statement.span);
                }
                collect_result_bindings(body, bindings);
            }
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => {
                if matches!(head, ExpectHead::Bind { name, .. } if name == "result") {
                    bindings.push(statement.span);
                }
                collect_result_bindings(body, bindings);
                for arm in excepts {
                    if arm.as_.as_deref() == Some("result") {
                        bindings.push(arm.span);
                    }
                    collect_result_bindings(&arm.body, bindings);
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "scope" => collect_result_bindings(body, bindings),
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "supervise" => {
                for statement in body.iter().filter(|statement| !supervise_config(statement)) {
                    collect_result_bindings(std::slice::from_ref(statement), bindings);
                }
            }
            StmtKind::Def(def) if def.name == "result" => bindings.push(def.span),
            // Nested functions and non-executable DSL directive bodies own
            // separate binding semantics. `scope` and `supervise` work run in
            // this callable environment and are traversed above.
            StmtKind::Def(_) | StmtKind::Directive { .. } => {}
            _ => {}
        }
    }
}

fn target_binds_result(target: &AssignTarget) -> bool {
    match target {
        AssignTarget::Name(name) => name == "result",
        AssignTarget::Pattern(pattern) => pattern_binds_result(pattern),
        AssignTarget::Expr(_) => false,
    }
}

fn pattern_binds_result(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Bind(name) => name == "result",
        PatternKind::Ctor { args, fields, .. } => {
            args.iter().any(pattern_binds_result)
                || fields
                    .iter()
                    .any(|(_, pattern)| pattern_binds_result(pattern))
        }
        PatternKind::Tuple(patterns) | PatternKind::Or(patterns) => {
            patterns.iter().any(pattern_binds_result)
        }
        _ => false,
    }
}

fn check_midbody_requires(
    owner: &str,
    body: &[Stmt],
    file: &str,
    src: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let mut requires = Vec::new();
    collect_executable_requires(body, &mut requires);
    for span in requires {
        diags.push(Diagnostic::new(
            file,
            src,
            span,
            format!(
                "`require` in `{owner}` is boundary-only; move it into the leading contract preamble or use `ensure` for a statement assertion"
            ),
        ));
    }
}

fn check_nonboundary_requires(
    owner: &str,
    body: &[Stmt],
    file: &str,
    src: &str,
    diags: &mut Vec<Diagnostic>,
) {
    let mut requires = Vec::new();
    collect_executable_requires(body, &mut requires);
    for span in requires {
        diags.push(Diagnostic::new(
            file,
            src,
            span,
            format!(
                "`require` in `{owner}` is boundary-only, but this body has no callable boundary; use `ensure` for a statement assertion"
            ),
        ));
    }
}

fn collect_executable_requires(body: &[Stmt], requires: &mut Vec<Span>) {
    for statement in body {
        match &statement.kind {
            StmtKind::Require(_) => requires.push(statement.span),
            StmtKind::If { arms, else_ } => {
                for (_, arm) in arms {
                    collect_executable_requires(arm, requires);
                }
                if let Some(else_) = else_ {
                    collect_executable_requires(else_, requires);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => collect_executable_requires(body, requires),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_executable_requires(&arm.body, requires);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_executable_requires(body, requires);
                for arm in excepts {
                    collect_executable_requires(&arm.body, requires);
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "scope" => collect_executable_requires(body, requires),
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "supervise" => {
                for statement in body.iter().filter(|statement| !supervise_config(statement)) {
                    collect_executable_requires(std::slice::from_ref(statement), requires);
                }
            }
            // Nested functions own callable boundaries. Non-executable DSL
            // suites such as `heal` own contracts rather than assertions.
            StmtKind::Def(_) | StmtKind::Directive { .. } => {}
            _ => {}
        }
    }
}

fn supervise_config(statement: &Stmt) -> bool {
    matches!(
        &statement.kind,
        StmtKind::Directive { name, .. }
            if matches!(name.as_str(), "restart" | "fallback" | "heal" | "on_error")
    )
}

// ----------------------------------------------------------------------------
// §3.6 effect-row discipline
//
// An omitted `!{...}` row is *inferred* (fail-closed), never a wildcard grant.
// The declared surface must state the row explicitly once a module opts into
// `assure silver`+, and the `!{*}` all-effects wildcard is a loud escape hatch
// permitted only at `assure bronze` (a warning there, an error above).
// ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Grade {
    Bronze,
    Silver,
    Gold,
}

impl Grade {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "bronze" => Some(Self::Bronze),
            "silver" => Some(Self::Silver),
            "gold" => Some(Self::Gold),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Grade::Bronze => "bronze",
            Grade::Silver => "silver",
            Grade::Gold => "gold",
        }
    }
    /// `silver`/`gold` require every declared function to state its effect row.
    fn requires_explicit_rows(self) -> bool {
        matches!(self, Grade::Silver | Grade::Gold)
    }
}

fn manifest_grade(root: &Path) -> Result<Grade, String> {
    let config = crate::config::Config::load(root)?;
    let Some(value) = config.values.get("assurance.default") else {
        return Ok(Grade::Bronze);
    };
    Grade::parse(value).ok_or_else(|| {
        format!("invalid sema.toml [assurance] default {value:?}; expected bronze|silver|gold")
    })
}

/// A narrower module declaration cannot lower the manifest assurance floor.
fn module_grade(
    file: &str,
    src: &str,
    module: &Module,
    floor: Grade,
    diags: &mut Vec<Diagnostic>,
) -> Grade {
    let mut grade = floor;
    for decl in &module.decls {
        if let DeclKind::Assure { grade: g } = &decl.kind {
            match Grade::parse(g) {
                Some(declared) => grade = grade.max(declared),
                None => diags.push(Diagnostic::new(
                    file,
                    src,
                    decl.span,
                    format!("invalid assurance grade {g:?}; expected bronze, silver, or gold"),
                )),
            }
        }
    }
    grade
}

/// A function decorator is an assurance floor, never a downgrade.
/// Malformed decorators are diagnosed by `decorator_contracts`.
fn function_grade(def: &FnDef, floor: Grade) -> Grade {
    def.decorators
        .iter()
        .filter(|decorator| decorator.name.as_slice() == ["assure"])
        .filter_map(|decorator| {
            let args = decorator.args.as_ref()?;
            if !args.kwargs.is_empty() || args.args.len() != 1 {
                return None;
            }
            let value = match &args.args[0].kind {
                ExprKind::Name(value) | ExprKind::Lit(Lit::Str(value)) => value,
                _ => return None,
            };
            Grade::parse(value)
        })
        .fold(floor, Grade::max)
}

// Directives legitimately reachable inside an executable `def`/`simulate def`
// body (directly or via `supervise`/`scope` nesting). Anything else in that
// position parses into an inert directive that has no runtime effect — almost
// always a typo (`esnure false`) or a misplaced suite clause (`allow:` in a
// def). Suite bodies (policy/container/collector/monitor/template/…) are not
// `def`s and are never walked, so their directives are not flagged.
const KNOWN_DEF_DIRECTIVES: &[&str] = &[
    // Executed / handled in def, simulate, and ported-def bodies.
    "supervise",
    "scope",
    "solve",
    // solve-block clauses: the backtracking solver executes both
    // (tests/solver.rs); the lint recurses into `solve:` bodies, so they
    // must be whitelisted or proven-live syntax gets a false warning.
    "var",
    "constraint",
    "budget",
    "use",
    "repair",
    "differential",
    // supervise / heal block clauses. `lane` and `enter` were removed from
    // this list on purpose: the runtime only journals them as generic
    // directives inside def bodies (no semantics), so accepting them silently
    // was itself the §3.6 no-op footgun. `lane` remains a real clause in
    // `worker` profiles (suite bodies are not walked by this lint).
    "heal",
    "restart",
    "fallback",
    "rollout",
    // template / event body clauses (harmless to accept in def position too).
    "role",
    "text",
    "on",
    "handle",
];

/// Warn on directive-shaped statements in a `def` body that no runtime handler
/// recognizes — surfacing the permissive parser's silent-no-op footgun (§5.9).
fn unrecognized_directives(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) => check_dir_block(&def.body, file, src, false, diags),
            DeclKind::Circuit(circuit) => {
                check_dir_block(&circuit.callable.body, file, src, false, diags)
            }
            _ => {}
        }
    }
}

fn check_dir_block(
    block: &[Stmt],
    file: &str,
    src: &str,
    in_heal: bool,
    diags: &mut Vec<Diagnostic>,
) {
    for stmt in block {
        check_dir_stmt(stmt, file, src, in_heal, diags);
    }
}

fn check_dir_stmt(stmt: &Stmt, file: &str, src: &str, in_heal: bool, diags: &mut Vec<Diagnostic>) {
    match &stmt.kind {
        StmtKind::Directive {
            name, kwargs, body, ..
        } => {
            if !KNOWN_DEF_DIRECTIVES.contains(&name.as_str()) {
                diags.push(Diagnostic::warn(
                    file,
                    src,
                    stmt.span,
                    format!("unrecognized statement `{name}` — parsed but ignored at runtime (no effect); likely a typo or a misplaced clause"),
                ));
            }
            // Honesty warnings for accepted-but-partial clauses (§5.11):
            // `rollout` has semantics (journaled stages) only inside `heal:`;
            // `restart window=` and `heal window=`/`scope=` are recorded in
            // the journal but not enforced yet. `heal budget=` IS enforced.
            match name.as_str() {
                "rollout" if !in_heal => diags.push(Diagnostic::warn(
                    file,
                    src,
                    stmt.span,
                    "`rollout` stages are recorded only inside a `heal:` block; here it is parsed but ignored — move it under `heal:`".to_string(),
                )),
                "restart" if kwargs.iter().any(|(k, _)| k == "window") => {
                    diags.push(Diagnostic::warn(
                        file,
                        src,
                        stmt.span,
                        "`restart window=` is recorded in the journal but not enforced yet (§5.11 target); only `limit=` bounds the retries".to_string(),
                    ))
                }
                "heal" => {
                    for key in ["window", "scope"] {
                        if kwargs.iter().any(|(k, _)| k == key) {
                            diags.push(Diagnostic::warn(
                                file,
                                src,
                                stmt.span,
                                format!("`heal {key}=` is recorded in the journal but not enforced yet (§5.11 target); `budget=` is enforced"),
                            ));
                        }
                    }
                }
                _ => {}
            }
            if let Some(b) = body {
                check_dir_block(b, file, src, in_heal || name == "heal", diags);
            }
        }
        StmtKind::If { arms, else_ } => {
            for (_, b) in arms {
                check_dir_block(b, file, src, in_heal, diags);
            }
            if let Some(b) = else_ {
                check_dir_block(b, file, src, in_heal, diags);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => check_dir_block(body, file, src, in_heal, diags),
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                check_dir_block(&arm.body, file, src, in_heal, diags);
            }
        }
        StmtKind::Expect { body, excepts, .. } => {
            check_dir_block(body, file, src, in_heal, diags);
            for ex in excepts {
                check_dir_block(&ex.body, file, src, in_heal, diags);
            }
        }
        StmtKind::Def(f) => check_dir_block(&f.body, file, src, in_heal, diags),
        _ => {}
    }
}

fn effect_rows(
    file: &str,
    src: &str,
    module: &Module,
    base_grade: Grade,
    diags: &mut Vec<Diagnostic>,
) {
    let mut defs: Vec<&FnDef> = Vec::new();
    for decl in &module.decls {
        collect_fndefs_decl(&decl.kind, &mut defs);
    }
    for def in defs {
        let grade = function_grade(def, base_grade);
        // Exempt from the explicit-row requirement: interface signatures
        // (row lives on the `impl`), `simulate`/`by` model-backed defs (row
        // derived from the body, §5.22), and `ported def ... from "..."` (row
        // derived from the differential-tested port, INTEROP).
        if def.sig_only || def.simulate || def.by.is_some() || def.from.is_some() {
            continue;
        }
        match &def.effects {
            Some(effects) if row_is_wildcard(effects) => {
                if grade.requires_explicit_rows() {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "effect row `!{{*}}` (all effects) is not allowed in `{}()` at `assure {}`; declare an explicit row",
                            def.name,
                            grade.label()
                        ),
                    ));
                } else {
                    diags.push(Diagnostic::warn(
                        file,
                        src,
                        def.span,
                        format!(
                            "effect row `!{{*}}` grants all effects in `{}()`; narrow it to the capabilities used before `assure silver`",
                            def.name
                        ),
                    ));
                }
            }
            None if grade.requires_explicit_rows() => {
                diags.push(Diagnostic::new(
                    file,
                    src,
                    def.span,
                    format!(
                        "`{}()` has no effect row; `assure {}` requires an explicit `!{{...}}` (use `!{{}}` for pure). An omitted row is inferred, never a wildcard",
                        def.name,
                        grade.label()
                    ),
                ));
            }
            _ => {}
        }
    }
}

fn collect_fndefs_decl<'a>(kind: &'a DeclKind, out: &mut Vec<&'a FnDef>) {
    match kind {
        // `provide` has no effect-row slot in the grammar (§5.15) — a DI
        // provider cannot declare one, so it is not walked here.
        DeclKind::Def(d) => {
            out.push(d);
            collect_fndefs_block(&d.body, out);
        }
        DeclKind::Provide(d) => collect_fndefs_block(&d.body, out),
        DeclKind::Agent(a) => collect_fndefs_block(&a.callable.body, out),
        DeclKind::Circuit(c) => {
            out.push(&c.callable);
            collect_fndefs_block(&c.callable.body, out);
        }
        DeclKind::Struct(s) => collect_fndefs_block(&s.items, out),
        DeclKind::Enum(e) => collect_fndefs_block(&e.items, out),
        DeclKind::Trait(t) => collect_fndefs_block(&t.body, out),
        DeclKind::Impl(i) => collect_fndefs_block(&i.items, out),
        DeclKind::Bridge(b) => collect_fndefs_block(&b.items, out),
        DeclKind::Suite(s) => collect_fndefs_block(&s.body, out),
        DeclKind::Operator(operator) => collect_fndefs_block(&operator.body, out),
        DeclKind::Test { body, .. } => collect_fndefs_block(body, out),
        DeclKind::Stmt(statement) => collect_fndefs_block(std::slice::from_ref(statement), out),
        _ => {}
    }
}

fn collect_fndefs_block<'a>(block: &'a [Stmt], out: &mut Vec<&'a FnDef>) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(d) => {
                out.push(d);
                collect_fndefs_block(&d.body, out);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    collect_fndefs_block(body, out);
                }
                if let Some(body) = else_ {
                    collect_fndefs_block(body, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => collect_fndefs_block(body, out),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_fndefs_block(&arm.body, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_fndefs_block(body, out);
                for arm in excepts {
                    collect_fndefs_block(&arm.body, out);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_fndefs_block(body, out),
            _ => {}
        }
    }
}

/// Built-in effect namespaces (mirrors `loader::is_effect_path` + the
/// governance capability map). Rows are OPEN vocabulary — custom namespaces
/// are a feature (§3.6 "Custom capabilities") — so this list exists only to
/// catch near-miss typos of the built-ins, which would otherwise become
/// silently-inert custom markers.
const BUILTIN_EFFECT_NAMESPACES: &[&str] = &[
    "fs", "net", "code", "proc", "observe", "memory", "event", "env", "config", "package", "ui",
    "model", "db", "policy", "clock", "random", "ffi", "human", "agent",
];

/// Canonical row-level operations per built-in namespace (the codomain of the
/// runtime's effect derivation plus the governance map). Unknown ops on a
/// BUILT-IN namespace are near-certain typos (`fs.raed`): the row would
/// declare authority nothing ever checks.
fn builtin_row_ops(ns: &str) -> Option<&'static [&'static str]> {
    Some(match ns {
        "fs" => &["read", "write"],
        "net" => &["connect", "listen", "send"],
        "code" => &["exec", "patch", "gen"],
        "proc" => &["run", "spawn"],
        "db" => &["read", "write"],
        "env" => &["read", "write"],
        "memory" => &["read", "write"],
        "model" => &["invoke", "embed", "load"],
        "ui" => &["render", "notify"],
        "human" => &["approve"],
        "observe" => &["record", "export"],
        "event" => &["emit"],
        "config" => &["read"],
        "package" => &["install"],
        "clock" => &["read"],
        "ffi" => &["call"],
        "agent" => &["spawn"],
        "policy" => &["change"],
        _ => return None,
    })
}

/// Levenshtein distance — used only to detect one-edit typos.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (prev[j + 1] + 1).min(current[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut current);
    }
    prev[b.len()]
}

/// Warn on effect-row entries that look like typos of built-in capabilities:
/// an unknown namespace one edit away from a built-in, or an unknown operation
/// on a built-in namespace. Genuinely custom capabilities (distinct names,
/// e.g. `mysql.query`) pass silently — the row vocabulary is open by design.
fn effect_row_typos(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let mut defs: Vec<&FnDef> = Vec::new();
    for decl in &module.decls {
        collect_fndefs_decl(&decl.kind, &mut defs);
    }
    for def in defs {
        let Some(effects) = &def.effects else {
            continue;
        };
        for effect in effects {
            let path = effect.path.join(".");
            if path == "*" {
                continue;
            }
            let ns = effect.path.first().map(String::as_str).unwrap_or("");
            if let Some(ops) = builtin_row_ops(ns) {
                if let Some(op) = effect.path.get(1) {
                    if !ops.contains(&op.as_str()) {
                        diags.push(Diagnostic::warn(
                            file,
                            src,
                            effect.span,
                            format!(
                                "effect `{path}` in `{}()` names an unknown operation on the built-in namespace `{ns}` (canonical: {}) — nothing checks this authority; likely a typo",
                                def.name,
                                ops.join(", ")
                            ),
                        ));
                    }
                }
            } else if let Some(builtin) = BUILTIN_EFFECT_NAMESPACES
                .iter()
                .find(|builtin| edit_distance(ns, builtin) <= 1)
            {
                diags.push(Diagnostic::warn(
                    file,
                    src,
                    effect.span,
                    format!(
                        "effect namespace `{ns}` in `{}()` is one edit away from the built-in `{builtin}` — likely a typo (custom capability names are allowed; pick a distinct name to silence this)",
                        def.name
                    ),
                ));
            }
        }
    }
}

fn duplicate_defs(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let mut seen: BTreeMap<String, Span> = BTreeMap::new();
    for decl in &module.decls {
        if let DeclKind::Struct(value) = &decl.kind {
            let evidence = match value.name.as_str() {
                "LeanCheckResult" => Some("authenticated Lean evidence"),
                "SmtResult" | "SmtProofObject" => Some("checked SMT evidence"),
                "CasResult" => Some("immutable external CAS evidence"),
                _ => None,
            };
            if let Some(kind) = evidence {
                diags.push(Diagnostic::new(
                    file,
                    src,
                    decl.span,
                    format!("`{}` is reserved for {kind}", value.name),
                ));
            }
        }
        if let Some((name, span)) = decl_name_span(decl) {
            if seen.contains_key(&name) {
                diags.push(Diagnostic::new(
                    file,
                    src,
                    span,
                    format!("duplicate definition of `{name}`"),
                ));
            } else {
                seen.insert(name, span);
            }
        }
    }
}

fn decorator_contracts(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let mut valid = BTreeSet::from(["inject".to_string(), "provides".to_string()]);
    let mut declared = BTreeSet::new();
    let mut qualified = BTreeSet::new();
    let service_methods = module
        .decls
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclKind::Suite(service) if service.kw == "service" => Some(&service.body),
            _ => None,
        })
        .flatten()
        .filter_map(|statement| match &statement.kind {
            StmtKind::Def(method) => Some(&**method as *const FnDef as usize),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Import {
                module,
                names,
                alias,
                ..
            } => match names {
                Some(names) => valid.extend(
                    names
                        .iter()
                        .map(|(name, alias)| alias.clone().unwrap_or_else(|| name.clone())),
                ),
                None => {
                    qualified.insert(
                        alias
                            .clone()
                            .or_else(|| module.last().cloned())
                            .unwrap_or_default(),
                    );
                }
            },
            DeclKind::Def(def) | DeclKind::Provide(def) => {
                valid.insert(def.name.clone());
                declared.insert(def.name.clone());
            }
            DeclKind::Suite(suite) if matches!(suite.kw.as_str(), "policy" | "container") => {
                valid.insert(suite.name.clone());
                declared.insert(suite.name.clone());
            }
            _ => {
                if let Some((name, _)) = decl_name_span(decl) {
                    declared.insert(name);
                }
            }
        }
    }
    visit_decorated_defs(module, &mut |def, top_level| {
        let mut native_seen = BTreeSet::new();
        for decorator in &def.decorators {
            let name = decorator.name.join(".");
            let head = decorator.name.first().cloned().unwrap_or_default();
            if matches!(
                name.as_str(),
                "inject" | "provides" | "assure" | "idempotent"
            ) {
                if !native_seen.insert(name.clone()) {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        decorator.span,
                        format!("duplicate native decorator `@{name}` on `{}`", def.name),
                    ));
                    continue;
                }
                if name == "provides" {
                    let valid_args = decorator.args.as_ref().is_some_and(|args| {
                        args.kwargs.is_empty()
                            && args.args.len() == 1
                            && matches!(&args.args[0].kind, ExprKind::Lit(Lit::Str(cap)) if !cap.is_empty())
                    });
                    if !top_level || !valid_args {
                        diags.push(Diagnostic::new(
                            file,
                            src,
                            decorator.span,
                            "@provides is top-level only and requires exactly one non-empty string literal"
                                .to_string(),
                        ));
                    }
                }
                if name == "assure" {
                    let valid_args = decorator.args.as_ref().is_some_and(|args| {
                        args.kwargs.is_empty()
                            && args.args.len() == 1
                            && matches!(
                                &args.args[0].kind,
                                ExprKind::Name(grade) | ExprKind::Lit(Lit::Str(grade))
                                    if matches!(grade.as_str(), "bronze" | "silver" | "gold")
                            )
                    });
                    if !valid_args {
                        diags.push(Diagnostic::new(
                            file,
                            src,
                            decorator.span,
                            "@assure requires exactly one grade: bronze, silver, or gold"
                                .to_string(),
                        ));
                    }
                }
                if name == "idempotent" {
                    let has_no_arguments = decorator
                        .args
                        .as_ref()
                        .is_none_or(|args| args.args.is_empty() && args.kwargs.is_empty());
                    if !service_methods.contains(&((def as *const FnDef) as usize))
                        || !def.sig_only
                        || !has_no_arguments
                    {
                        diags.push(Diagnostic::new(
                            file,
                            src,
                            decorator.span,
                            "@idempotent is argument-free and valid only on service method signatures"
                                .to_string(),
                        ));
                    }
                }
                continue;
            }
            let resolves = if decorator.name.len() > 1 {
                qualified.contains(&head)
            } else {
                valid.contains(&head)
            };
            if !resolves {
                let message = if declared.contains(&head) {
                    format!("`@{name}` is not a function, policy, or container decorator")
                } else {
                    format!("unknown decorator `@{name}`")
                };
                diags.push(Diagnostic::new(file, src, decorator.span, message));
            }
        }
        if def
            .decorators
            .iter()
            .any(|decorator| decorator.name.as_slice() == ["inject"])
        {
            if let Err(error) = crate::decorator::inject_targets(def) {
                diags.push(Diagnostic::new(file, src, def.span, error));
            }
        }
    });
}

fn visit_decorated_defs(module: &Module, visit: &mut impl FnMut(&FnDef, bool)) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def) => {
                visit(def, true);
                visit_decorated_block(&def.body, visit);
            }
            DeclKind::Agent(agent) => {
                visit(&agent.callable, true);
                visit_decorated_block(&agent.callable.body, visit);
            }
            DeclKind::Circuit(circuit) => {
                visit(&circuit.callable, true);
                visit_decorated_block(&circuit.callable.body, visit);
            }
            DeclKind::Struct(value) => visit_decorated_block(&value.items, visit),
            DeclKind::Enum(value) => visit_decorated_block(&value.items, visit),
            DeclKind::Trait(value) | DeclKind::Suite(value) => {
                visit_decorated_block(&value.body, visit)
            }
            DeclKind::Impl(value) => visit_decorated_block(&value.items, visit),
            DeclKind::Bridge(value) => visit_decorated_block(&value.items, visit),
            DeclKind::Operator(operator) => visit_decorated_block(&operator.body, visit),
            DeclKind::Test { body, .. } => visit_decorated_block(body, visit),
            DeclKind::Stmt(statement) => {
                visit_decorated_block(std::slice::from_ref(statement), visit)
            }
            _ => {}
        }
    }
}

fn visit_decorated_block(block: &[Stmt], visit: &mut impl FnMut(&FnDef, bool)) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => {
                visit(def, false);
                visit_decorated_block(&def.body, visit);
            }
            StmtKind::If { arms, else_ } => {
                for (_, block) in arms {
                    visit_decorated_block(block, visit);
                }
                if let Some(block) = else_ {
                    visit_decorated_block(block, visit);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => visit_decorated_block(body, visit),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    visit_decorated_block(&arm.body, visit);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                visit_decorated_block(body, visit);
                for arm in excepts {
                    visit_decorated_block(&arm.body, visit);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => visit_decorated_block(body, visit),
            _ => {}
        }
    }
}

fn provider_collisions(modules: &[(String, String, String, Module)], diags: &mut Vec<Diagnostic>) {
    let mut providers = BTreeMap::new();
    for (_, file, src, module) in modules {
        visit_decorated_defs(module, &mut |def, top_level| {
            if !top_level {
                return;
            }
            for decorator in &def.decorators {
                if decorator.name.as_slice() != ["provides"] {
                    continue;
                }
                let Some(capability) = decorator.args.as_ref().and_then(|args| {
                    if args.kwargs.is_empty() && args.args.len() == 1 {
                        match &args.args[0].kind {
                            ExprKind::Lit(Lit::Str(capability)) if !capability.is_empty() => {
                                Some(capability.clone())
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                }) else {
                    continue;
                };
                if let Some(first) = providers.insert(capability.clone(), def.name.clone()) {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        decorator.span,
                        format!(
                            "duplicate @provides(\"{capability}\") registration on `{}`; already provided by `{first}`",
                            def.name
                        ),
                    ));
                }
            }
        });
    }
}

/// Verify each policy's `examples:` against the policy itself (§5.8) — the same
/// pure AST→verdict the loader enforces, so a contradictory example fails
/// `sema check` instead of surfacing only when `sema run` loads the project.
fn policy_examples(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for decl in &module.decls {
        let DeclKind::Suite(s) = &decl.kind else {
            continue;
        };
        if s.kw != "policy" {
            continue;
        }
        let policy = crate::loader::parse_policy(s);
        if let Err(message) = crate::loader::verify_policy_examples(&policy) {
            diags.push(Diagnostic::new(file, src, decl.span, message));
        }
    }
}

fn decl_name_span(decl: &Decl) -> Option<(String, Span)> {
    let name = match &decl.kind {
        DeclKind::Def(d) => d.name.clone(),
        DeclKind::Agent(a) => a.callable.name.clone(),
        DeclKind::Circuit(c) => c.callable.name.clone(),
        DeclKind::Provide(d) => d.name.clone(),
        DeclKind::Struct(s) => s.name.clone(),
        DeclKind::Enum(e) => e.name.clone(),
        DeclKind::Trait(t) => t.name.clone(),
        DeclKind::Model { name, .. } => name.clone(),
        DeclKind::Bridge(b) => b.name.clone(),
        DeclKind::Suite(s) => s.name.clone(),
        DeclKind::Equation(eq) => eq.name.clone(),
        _ => return None,
    };
    Some((name, decl.span))
}

// ----------------------------------------------------------------------------
// §3.9 trait conformance
//
// A user-defined trait's *required* methods (signature-only) must be provided
// by every conforming type (in its body or an `impl`), unless a *default* in the
// trait chain supplies them. Supertraits flow their obligations down. Generic
// bounds (`[T: Ord]`), conformance lists, and supertraits must name a known
// trait; unknown names are flagged (warning) when the whole project is in view.
// ----------------------------------------------------------------------------

/// Prelude traits assumed to exist and to be satisfied by derivation (§3.9), so
/// conformance to them is never a missing-method error and naming them is never
/// an "unknown trait" warning.
const PRELUDE_TRAITS: &[&str] = &[
    "Semantic",
    "Iterable",
    "Iterator",
    "Hashable",
    "Eq",
    "Ord",
    "Mergeable",
    "Scoped",
    "Error",
    "Comparable",
    "Clone",
    "Default",
    "Display",
];

struct TraitSpec {
    supertraits: Vec<String>,
    /// Required (signature-only) method names.
    required: BTreeSet<String>,
    /// Default (provided-body) method names.
    provided: BTreeSet<String>,
}

fn gather_traits(modules: &[&Module]) -> BTreeMap<String, TraitSpec> {
    let mut map = BTreeMap::new();
    for module in modules {
        for decl in &module.decls {
            let DeclKind::Trait(t) = &decl.kind else {
                continue;
            };
            let mut required = BTreeSet::new();
            let mut provided = BTreeSet::new();
            for stmt in &t.body {
                if let StmtKind::Def(d) = &stmt.kind {
                    if d.sig_only {
                        required.insert(d.name.clone());
                    } else {
                        provided.insert(d.name.clone());
                    }
                }
            }
            map.insert(
                t.name.clone(),
                TraitSpec {
                    supertraits: t.on.clone().unwrap_or_default(),
                    required,
                    provided,
                },
            );
        }
    }
    map
}

/// Per-type set of method names the program defines (struct/enum bodies plus
/// every `impl [Trait for] Type` block).
fn gather_provided(modules: &[&Module]) -> BTreeMap<String, BTreeSet<String>> {
    let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let add = |ty: String, body: &[Stmt], map: &mut BTreeMap<String, BTreeSet<String>>| {
        let set = map.entry(ty).or_default();
        for stmt in body {
            if let StmtKind::Def(d) = &stmt.kind {
                set.insert(d.name.clone());
            }
        }
    };
    for module in modules {
        for decl in &module.decls {
            match &decl.kind {
                DeclKind::Struct(s) => add(s.name.clone(), &s.items, &mut map),
                DeclKind::Enum(e) => add(e.name.clone(), &e.items, &mut map),
                DeclKind::Impl(i) => add(type_last(&i.for_type), &i.items, &mut map),
                _ => {}
            }
        }
    }
    map
}

/// Last path segment of a type (`a.b.C[T]` → `C`).
fn type_last(t: &Type) -> String {
    match &t.kind {
        TypeKind::Named { path, .. } => path.last().cloned().unwrap_or_default(),
        _ => String::new(),
    }
}

/// Accumulate, over a trait and its transitive supertraits, the union of
/// required method names and the union of default method names.
fn trait_obligations(
    name: &str,
    traits: &BTreeMap<String, TraitSpec>,
    required: &mut BTreeSet<String>,
    defaults: &mut BTreeSet<String>,
    seen: &mut BTreeSet<String>,
) {
    if !seen.insert(name.to_string()) {
        return;
    }
    let Some(spec) = traits.get(name) else { return };
    required.extend(spec.required.iter().cloned());
    defaults.extend(spec.provided.iter().cloned());
    for sup in &spec.supertraits {
        trait_obligations(sup, traits, required, defaults, seen);
    }
}

fn known_trait(name: &str, traits: &BTreeMap<String, TraitSpec>) -> bool {
    traits.contains_key(name) || PRELUDE_TRAITS.contains(&name)
}

fn conformance(
    file: &str,
    src: &str,
    module: &Module,
    traits: &BTreeMap<String, TraitSpec>,
    provided: &BTreeMap<String, BTreeSet<String>>,
    full_view: bool,
    diags: &mut Vec<Diagnostic>,
) {
    let empty = BTreeSet::new();
    // Check one type's conformance to one trait at a given site.
    let check_conf = |ty: &str, trait_name: &str, span: Span, diags: &mut Vec<Diagnostic>| {
        if !known_trait(trait_name, traits) {
            if full_view {
                diags.push(Diagnostic::warn(
                    file, src, span,
                    format!("`{ty}` conforms to unknown trait `{trait_name}` (no trait declaration or prelude trait found)"),
                ));
            }
            return;
        }
        // Only user-defined traits carry checkable required methods; prelude
        // traits are satisfied by derivation.
        if !traits.contains_key(trait_name) {
            return;
        }
        let mut required = BTreeSet::new();
        let mut defaults = BTreeSet::new();
        let mut seen = BTreeSet::new();
        trait_obligations(trait_name, traits, &mut required, &mut defaults, &mut seen);
        let have = provided.get(ty).unwrap_or(&empty);
        let missing: Vec<String> = required
            .iter()
            .filter(|m| !defaults.contains(*m) && !have.contains(*m))
            .cloned()
            .collect();
        if !missing.is_empty() {
            diags.push(Diagnostic::new(
                file,
                src,
                span,
                format!(
                    "`{ty}` does not implement trait `{trait_name}`: missing required method{} {}",
                    if missing.len() == 1 { "" } else { "s" },
                    missing
                        .iter()
                        .map(|m| format!("`{m}`"))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ));
        }
    };

    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Struct(s) => {
                for t in &s.traits {
                    check_conf(&s.name, t, decl.span, diags);
                }
                bound_names(
                    file,
                    src,
                    &s.type_params,
                    traits,
                    full_view,
                    decl.span,
                    diags,
                );
            }
            DeclKind::Enum(e) => {
                for t in &e.traits {
                    check_conf(&e.name, t, decl.span, diags);
                }
                bound_names(
                    file,
                    src,
                    &e.type_params,
                    traits,
                    full_view,
                    decl.span,
                    diags,
                );
            }
            DeclKind::Impl(i) => {
                if let Some(tn) = &i.trait_name {
                    check_conf(&type_last(&i.for_type), tn, decl.span, diags);
                }
            }
            DeclKind::Trait(t) => {
                if full_view {
                    for sup in t.on.clone().unwrap_or_default() {
                        if !known_trait(&sup, traits) {
                            diags.push(Diagnostic::warn(
                                file,
                                src,
                                decl.span,
                                format!("trait `{}` names unknown supertrait `{sup}`", t.name),
                            ));
                        }
                    }
                }
            }
            DeclKind::Def(d) => {
                bound_names(
                    file,
                    src,
                    &d.type_params,
                    traits,
                    full_view,
                    decl.span,
                    diags,
                );
            }
            _ => {}
        }
    }
}

/// Warn on generic bounds that don't name a known trait (full view only).
fn bound_names(
    file: &str,
    src: &str,
    params: &[TypeParam],
    traits: &BTreeMap<String, TraitSpec>,
    full_view: bool,
    span: Span,
    diags: &mut Vec<Diagnostic>,
) {
    if !full_view {
        return;
    }
    for p in params {
        for b in &p.bounds {
            if !known_trait(b, traits) {
                diags.push(Diagnostic::warn(
                    file,
                    src,
                    span,
                    format!(
                        "type parameter `{}` is bounded by unknown trait `{b}`",
                        p.name
                    ),
                ));
            }
        }
    }
}

fn top_level_names(module: &Module) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(d) | DeclKind::Provide(d) => {
                set.insert(d.name.clone());
            }
            DeclKind::Agent(a) => {
                set.insert(a.callable.name.clone());
            }
            DeclKind::Circuit(c) => {
                set.insert(c.callable.name.clone());
            }
            DeclKind::Struct(s) => {
                set.insert(s.name.clone());
            }
            DeclKind::Enum(e) => {
                set.insert(e.name.clone());
            }
            DeclKind::Trait(t) => {
                set.insert(t.name.clone());
            }
            DeclKind::Model { name, .. } => {
                set.insert(name.clone());
            }
            DeclKind::Bridge(b) => {
                set.insert(b.name.clone());
            }
            DeclKind::Suite(s) => {
                set.insert(s.name.clone());
                // policy-embedded helper functions are exported too
                if s.kw == "policy" {
                    for stmt in &s.body {
                        if let StmtKind::Def(d) = &stmt.kind {
                            set.insert(d.name.clone());
                        }
                    }
                }
            }
            DeclKind::Equation(eq) => {
                set.insert(eq.name.clone());
            }
            _ => {}
        }
    }
    set
}

/// Agent/circuit-specific static guarantees. Authority is derived for agents,
/// so author-written rows are rejected; bounded recursion is mandatory at
/// silver/gold wherever a circuit can spawn dynamic children.
fn agentic_declarations(
    file: &str,
    src: &str,
    module: &Module,
    base_grade: Grade,
    diags: &mut Vec<Diagnostic>,
) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Agent(agent) => {
                let def = &agent.callable;
                let grade = function_grade(def, base_grade);
                if def.params.iter().any(|p| p.ty.is_none()) || def.ret.is_none() {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "agent `{}` requires typed inputs and a return type",
                            def.name
                        ),
                    ));
                }
                if def.by.is_none() {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!("agent `{}` requires a `by <model>` binding", def.name),
                    ));
                }
                if def.effects.is_some() {
                    diags.push(Diagnostic::new(file, src, def.span, format!("agent `{}` effects are derived from its model, tools, and delegation pool; remove the authored effect row", def.name)));
                }
                if grade.requires_explicit_rows() && !has_budget(def, "model_calls") {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "agent `{}` needs an explicit `budget model_calls=...` at assure {}",
                            def.name,
                            grade.label()
                        ),
                    ));
                }
                for stmt in &def.body {
                    match &stmt.kind {
                        StmtKind::Sem { .. }
                        | StmtKind::Require(_)
                        | StmtKind::Ensure(_)
                        | StmtKind::Check(_) => {}
                        StmtKind::Directive { name, .. } if matches!(name.as_str(), "use" | "budget") => {}
                        _ => diags.push(Diagnostic::new(file, src, stmt.span, format!("agent `{}` body may contain only sem/use/budget and completion contracts", def.name))),
                    }
                }
            }
            DeclKind::Circuit(circuit) => {
                let def = &circuit.callable;
                let grade = function_grade(def, base_grade);
                if def.params.iter().any(|p| p.ty.is_none()) || def.ret.is_none() {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "circuit `{}` requires typed inputs and a return type",
                            def.name
                        ),
                    ));
                }
                if def.by.is_some() {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "circuit `{}` cannot bind a model with `by`; call agents from its body",
                            def.name
                        ),
                    ));
                }
                let text = src
                    .get(def.span.start as usize..def.span.end as usize)
                    .unwrap_or("");
                let dynamic = text.contains("spawn ") || text.contains("Agent.build(");
                if dynamic {
                    let declares_spawn = def
                        .effects
                        .as_ref()
                        .is_some_and(|row| row.iter().any(|e| e.path.join(".") == "agent.spawn"));
                    if !declares_spawn {
                        diags.push(Diagnostic::new(
                            file,
                            src,
                            def.span,
                            format!(
                                "circuit `{}` spawns agents but does not declare `agent.spawn`",
                                def.name
                            ),
                        ));
                    }
                    if grade.requires_explicit_rows() {
                        for key in ["agents", "spawn_depth"] {
                            if !has_budget(def, key) {
                                diags.push(Diagnostic::new(file, src, def.span, format!("dynamically spawning circuit `{}` needs `budget {key}=...` at assure {}", def.name, grade.label())));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn has_budget(def: &FnDef, key: &str) -> bool {
    def.body.iter().any(|stmt| {
        matches!(&stmt.kind,
            StmtKind::Directive { name, kwargs, .. }
                if name == "budget" && kwargs.iter().any(|(name, _)| name == key)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_DIAGNOSTIC_FILE_ID: AtomicU64 = AtomicU64::new(0);

    fn diagnostics(source: &str) -> Vec<Diagnostic> {
        let id = NEXT_DIAGNOSTIC_FILE_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sema-decorator-check-{}-{id}.sema",
            std::process::id()
        ));
        std::fs::write(&path, source).unwrap();
        let diagnostics = check_file(&path);
        let _ = std::fs::remove_file(path);
        diagnostics
    }

    #[test]
    fn unknown_decorator_is_a_static_error() {
        let diagnostics = diagnostics("@MissingGuard\ndef main() -> int !{}:\n    return 1\n");
        assert!(diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("unknown decorator `@MissingGuard`")));
    }

    #[test]
    fn malformed_provides_is_a_static_error() {
        for decorator in [
            "@provides",
            "@provides()",
            "@provides(1)",
            "@provides(\"a\", \"b\")",
        ] {
            let source = format!("{decorator}\ndef main() -> int !{{}}:\n    return 1\n");
            assert!(diagnostics(&source)
                .iter()
                .any(|diagnostic| diagnostic.message.contains("requires exactly one")));
        }
    }

    #[test]
    fn declared_and_imported_decorators_are_accepted_statically() {
        let source = "from std.cache import memoize\n\ndef local(fn, args) -> any !{}:\n    return call(fn, args)\n\n@memoize\n@local\ndef main() -> int !{}:\n    return 1\n";
        assert!(!diagnostics(source)
            .iter()
            .any(|diagnostic| diagnostic.message.contains("decorator")));
    }

    #[test]
    fn authenticated_lean_evidence_name_is_reserved_statically() {
        let source = "struct LeanCheckResult:\n    accepted: bool\n";
        assert!(diagnostics(source).iter().any(|diagnostic| diagnostic
            .message
            .contains("reserved for authenticated Lean evidence")));
    }

    #[test]
    fn checked_smt_evidence_names_are_reserved_statically() {
        for name in ["SmtResult", "SmtProofObject"] {
            let source = format!("struct {name}:\n    accepted: bool\n");
            assert!(diagnostics(&source).iter().any(|diagnostic| diagnostic
                .message
                .contains("reserved for checked SMT evidence")));
        }
    }

    #[test]
    fn external_cas_evidence_name_is_reserved_statically() {
        let source = "struct CasResult:\n    verified: bool\n";
        assert!(diagnostics(source).iter().any(|diagnostic| diagnostic
            .message
            .contains("reserved for immutable external CAS evidence")));
    }

    #[test]
    fn contradictory_policy_example_fails_check() {
        // §5.8's verified claim: a scoped `allow: net.connect("host")` denies any
        // other endpoint — so an allow-example naming a different endpoint is a
        // contradiction `sema check` must report, same as `run` fails at load.
        let source = "policy Gateway:\n    allow:\n        net.connect(\"api.internal:443\")\n    examples:\n        allow:\n            net.connect(\"paste.example:443\")\n";
        let diagnostics = diagnostics(source);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == Severity::Error
                && diagnostic
                    .message
                    .contains("example claims `allow: net.connect` but the policy denies it")
        }));
    }

    #[test]
    fn consistent_policy_examples_pass_check() {
        let source = "policy Gateway:\n    allow:\n        net.connect(\"api.internal:443\")\n    forbid cap:\n        code.exec\n    examples:\n        allow:\n            net.connect(\"api.internal:443\")\n        deny:\n            code.exec(\"payload\")\n";
        assert!(!diagnostics(source)
            .iter()
            .any(|diagnostic| diagnostic.message.contains("example claims")));
    }

    #[test]
    fn solve_block_clauses_are_recognized_directives() {
        // `var`/`constraint` execute inside `solve:` (tests/solver.rs); the
        // silent-no-op lint must not flag proven-live solver syntax.
        let source = "def pick() -> int !{}:\n    solve:\n        var x in 1..5\n        constraint x > 3\n    return x\n";
        assert!(!diagnostics(source)
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unrecognized")));
    }

    #[test]
    fn inert_supervise_vocabulary_is_flagged_loudly() {
        // `lane`/`enter` have no runtime semantics inside def bodies (the
        // runtime journals them as generic directives); accepting them
        // silently was itself the no-op footgun. `lane` stays legal in
        // `worker` profiles, whose suite bodies this lint never walks.
        let source = "def robust(x: int) -> int !{}:\n    supervise cycle:\n        restart limit=2\n        lane best_effort\n        enter recovery\n        fallback 0\n        return x\n    return 0\n";
        let messages: Vec<String> = diagnostics(source)
            .iter()
            .map(|d| d.message.clone())
            .collect();
        for inert in ["`lane`", "`enter`"] {
            assert!(
                messages
                    .iter()
                    .any(|m| m.contains("unrecognized") && m.contains(inert)),
                "{inert} must be flagged: {messages:?}"
            );
        }
    }

    #[test]
    fn partial_supervise_clauses_warn_recorded_not_enforced() {
        let source = "def robust(x: int) -> int !{}:\n    supervise cycle:\n        restart limit=2, window=\"30s\"\n        rollout shadow -> canary -> full\n        heal budget=1, window=\"1h\", scope=patch:\n            require true\n            rollout shadow -> full\n        fallback 0\n        return x\n    return 0\n";
        let messages: Vec<String> = diagnostics(source)
            .iter()
            .map(|d| d.message.clone())
            .collect();
        assert!(messages
            .iter()
            .any(|m| m.contains("`restart window=` is recorded")));
        assert!(messages
            .iter()
            .any(|m| m.contains("`heal window=` is recorded")));
        assert!(messages
            .iter()
            .any(|m| m.contains("`heal scope=` is recorded")));
        // rollout OUTSIDE heal is ignored — flagged; INSIDE heal it is
        // recorded semantics and stays clean.
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.contains("`rollout` stages are recorded only inside"))
                .count(),
            1,
            "exactly the supervise-level rollout must warn: {messages:?}"
        );
        // budget= is enforced — no warning may target it.
        assert!(!messages
            .iter()
            .any(|m| m.contains("`heal budget=` is recorded")));
    }

    #[test]
    fn effect_row_typos_warn_but_custom_capabilities_pass() {
        // Near-miss namespace: one edit from a built-in.
        let typo_ns = "def f() -> int !{fss.read}:\n    return 1\n";
        assert!(diagnostics(typo_ns)
            .iter()
            .any(|d| d.message.contains("one edit away from the built-in `fs`")));
        // Unknown op on a built-in namespace.
        let typo_op = "def f() -> int !{fs.raed}:\n    return 1\n";
        assert!(diagnostics(typo_op).iter().any(|d| d
            .message
            .contains("unknown operation on the built-in namespace `fs`")));
        // A genuinely custom capability is a feature — silent.
        let custom = "def q() -> int !{mysql.query}:\n    return 7\n\ndef main() -> None !{mysql.query}:\n    print(q())\n";
        assert!(!diagnostics(custom)
            .iter()
            .any(|d| d.message.contains("typo") || d.message.contains("edit away")));
    }
}
