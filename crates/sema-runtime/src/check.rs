//! Static checks that don't require execution: parse errors, duplicate
//! top-level definitions, and imports that reference a name a sibling module
//! doesn't export. Undefined *call* targets are intentionally not flagged —
//! the corpus references illustrative helper stubs (see loader auto-handling).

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
    fn new(file: &str, src: &str, span: Span, message: String) -> Diagnostic {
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
    effect_rows(&file, &src, &module, &mut diags);
    agentic_declarations(&file, &src, &module, &mut diags);
    decorator_contracts(&file, &src, &module, &mut diags);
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
    let mut modules: Vec<(String, String, String, Module)> = Vec::new(); // (module, file, src, ast)
    let mut diags = Vec::new();

    let paths: Vec<std::path::PathBuf> = crate::loader::discover_project_modules(root, true)?
        .into_iter()
        .map(|(_, p)| p)
        .collect();

    for path in &paths {
        let file = path.display().to_string();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        match parser::parse(&src) {
            Ok(module) => {
                duplicate_defs(&file, &src, &module, &mut diags);
                effect_rows(&file, &src, &module, &mut diags);
                agentic_declarations(&file, &src, &module, &mut diags);
                decorator_contracts(&file, &src, &module, &mut diags);
                unrecognized_directives(&file, &src, &module, &mut diags);
                modules.push((name, file, src, module));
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
            let source_mod = path.last().cloned().unwrap_or_default();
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

// ----------------------------------------------------------------------------
// §3.6 effect-row discipline
//
// An omitted `!{...}` row is *inferred* (fail-closed), never a wildcard grant.
// The declared surface must state the row explicitly once a module opts into
// `assure silver`+, and the `!{*}` all-effects wildcard is a loud escape hatch
// permitted only at `assure bronze` (a warning there, an error above).
// ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grade {
    Bronze,
    Silver,
    Gold,
}

impl Grade {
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

/// Manifest default (`bronze`) < module `assure` (§5.18). The last module-level
/// `assure` wins.
fn module_grade(module: &Module) -> Grade {
    let mut grade = Grade::Bronze;
    for decl in &module.decls {
        if let DeclKind::Assure { grade: g } = &decl.kind {
            grade = match g.as_str() {
                "silver" => Grade::Silver,
                "gold" => Grade::Gold,
                _ => Grade::Bronze,
            };
        }
    }
    grade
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
    "budget",
    "use",
    "repair",
    "differential",
    // supervise / heal block clauses.
    "heal",
    "restart",
    "fallback",
    "enter",
    "lane",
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
            DeclKind::Def(def) => check_dir_block(&def.body, file, src, diags),
            DeclKind::Circuit(circuit) => check_dir_block(&circuit.callable.body, file, src, diags),
            _ => {}
        }
    }
}

fn check_dir_block(block: &[Stmt], file: &str, src: &str, diags: &mut Vec<Diagnostic>) {
    for stmt in block {
        check_dir_stmt(stmt, file, src, diags);
    }
}

fn check_dir_stmt(stmt: &Stmt, file: &str, src: &str, diags: &mut Vec<Diagnostic>) {
    match &stmt.kind {
        StmtKind::Directive { name, body, .. } => {
            if !KNOWN_DEF_DIRECTIVES.contains(&name.as_str()) {
                diags.push(Diagnostic::warn(
                    file,
                    src,
                    stmt.span,
                    format!("unrecognized statement `{name}` — parsed but ignored at runtime (no effect); likely a typo or a misplaced clause"),
                ));
            }
            if let Some(b) = body {
                check_dir_block(b, file, src, diags);
            }
        }
        StmtKind::If { arms, else_ } => {
            for (_, b) in arms {
                check_dir_block(b, file, src, diags);
            }
            if let Some(b) = else_ {
                check_dir_block(b, file, src, diags);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => check_dir_block(body, file, src, diags),
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                check_dir_block(&arm.body, file, src, diags);
            }
        }
        StmtKind::Expect { body, excepts, .. } => {
            check_dir_block(body, file, src, diags);
            for ex in excepts {
                check_dir_block(&ex.body, file, src, diags);
            }
        }
        StmtKind::Def(f) => check_dir_block(&f.body, file, src, diags),
        _ => {}
    }
}

fn effect_rows(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let grade = module_grade(module);
    let mut defs: Vec<&FnDef> = Vec::new();
    for decl in &module.decls {
        collect_fndefs_decl(&decl.kind, &mut defs);
    }
    for def in defs {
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
        DeclKind::Def(d) => out.push(d),
        DeclKind::Circuit(c) => out.push(&c.callable),
        DeclKind::Struct(s) => collect_fndefs_block(&s.items, out),
        DeclKind::Impl(i) => collect_fndefs_block(&i.items, out),
        DeclKind::Bridge(b) => collect_fndefs_block(&b.items, out),
        DeclKind::Suite(s) => collect_fndefs_block(&s.body, out),
        _ => {}
    }
}

fn collect_fndefs_block<'a>(block: &'a [Stmt], out: &mut Vec<&'a FnDef>) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(d) => out.push(d),
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_fndefs_block(body, out),
            _ => {}
        }
    }
}

fn duplicate_defs(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let mut seen: BTreeMap<String, Span> = BTreeMap::new();
    for decl in &module.decls {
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
            if matches!(name.as_str(), "inject" | "provides") {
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
            DeclKind::Test { body, .. } => visit_decorated_block(body, visit),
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
fn agentic_declarations(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let grade = module_grade(module);
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Agent(agent) => {
                let def = &agent.callable;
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

    fn diagnostics(source: &str) -> Vec<Diagnostic> {
        let path = std::env::temp_dir().join(format!(
            "sema-decorator-check-{}-{}.sema",
            std::process::id(),
            source.len()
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
}
