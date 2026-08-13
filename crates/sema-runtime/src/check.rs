//! Static checks that don't require execution: parse errors, duplicate
//! top-level definitions, and imports that reference a name a sibling module
//! doesn't export. Undefined *call* targets are not flagged here — they surface
//! as loud runtime NameErrors (there is no permissive stub fallback).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sema_core::ast::*;
use sema_core::parser;
use sema_core::span::{SourceMap, Span};

use crate::effect_infer::EffectSummary;
use crate::effects::{self, RowVerdict};
use crate::visibility::{self, ModuleSurface};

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
    // Single-file view: inference sees only this module, so a call into a
    // sibling is undetermined here and determined by `check_project`. That can
    // only ask for a row the project check does not, never the reverse.
    let effects = crate::typecheck::infer_effects(&[&module]);
    effect_rows(&file, &src, &module, grade, &effects, 0, &mut diags);
    agentic_declarations(&file, &src, &module, grade, &mut diags);
    contract_positions(&file, &src, &module, &mut diags);
    decorator_contracts(&file, &src, &module, &mut diags);
    policy_examples(&file, &src, &module, &mut diags);
    theorem_elaboration(&file, &src, &module, &mut diags);
    effect_row_typos(&file, &src, &module, &mut diags);
    unrecognized_directives(&file, &src, &module, &mut diags);
    // Single-file view: the whole-project type checker (which owns the rest of
    // the return-type rules) does not run here, so the two that need nothing
    // beyond this module are reported directly. `check_project` gets all of
    // them from `typecheck::check` instead, so neither is reported twice.
    exported_return_types(&file, &src, &module, &mut diags);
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
    let mut grades: Vec<Grade> = Vec::new();
    let manifest_grade = manifest_grade(root)?;

    let discovered = crate::loader::discover_project_modules(root, true)?;
    for (name, path) in &discovered {
        let file = path.display().to_string();
        let src = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        match parser::parse(&src) {
            Ok(module) => {
                duplicate_defs(&file, &src, &module, &mut diags);
                let grade = module_grade(&file, &src, &module, manifest_grade, &mut diags);
                grades.push(grade);
                agentic_declarations(&file, &src, &module, grade, &mut diags);
                contract_positions(&file, &src, &module, &mut diags);
                decorator_contracts(&file, &src, &module, &mut diags);
                policy_examples(&file, &src, &module, &mut diags);
                theorem_elaboration(&file, &src, &module, &mut diags);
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
    // in one module can be implemented by a type in another. Stdlib modules the
    // project imports join that view too — otherwise `struct T (Monoid)` against
    // a `std.algebra` trait reads as a conformance to an unknown trait and skips
    // every obligation, laws included.
    let project_mods: Vec<&Module> = modules.iter().map(|(_, _, _, m)| m).collect();
    let imported_stdlib = imported_stdlib_modules(&modules);
    let mut trait_mods = project_mods.clone();
    trait_mods.extend(imported_stdlib.iter().map(|(_, module)| module));
    let traits = gather_traits(&trait_mods);
    let provided = gather_provided(&trait_mods);
    for (_, file, src, module) in &modules {
        conformance(file, src, module, &traits, &provided, true, &mut diags);
    }

    // Static type checking (§3.1): conservative, whole-project — call arity,
    // struct fields, and literal/return base mismatches, only where certain.
    // Findings come back per module (same order) so each maps to its own file;
    // stdlib modules stay out of this pass, which reports against project files.
    let (per_module, effects) = crate::typecheck::check_and_infer(&project_mods);
    for ((_, file, src, _), findings) in modules.iter().zip(per_module) {
        for (span, msg) in findings {
            diags.push(Diagnostic::new(file, src, span, msg));
        }
    }

    // §3.6: which callables still owe an explicit row is decided from the same
    // whole-project inference, so it runs after the pass that produces it.
    for (index, ((_, file, src, module), grade)) in modules.iter().zip(&grades).enumerate() {
        effect_rows(file, src, module, *grade, &effects, index, &mut diags);
    }

    provider_collisions(&modules, &mut diags);

    import_visibility(root, &modules, &imported_stdlib, &mut diags);
    Ok(diags)
}

type CheckedModules = [(String, String, String, Module)];

/// Parse the stdlib modules the project imports, paired with the stem they are
/// importable under.
///
/// Two passes need them: trait/conformance checking, so a project implementing
/// a `std.*` trait is held to its obligations, and import resolution, so a
/// `std.*` import is held to the shipped module's public surface (§5.18) at
/// check time instead of only at load time. Only imported stems are parsed:
/// the stdlib is twenty-odd modules and `check` runs on every keystroke through
/// the LSP. A stdlib module that fails to parse is skipped — that is a compiler
/// bug, not a diagnostic to hang on a user's file.
fn imported_stdlib_modules(modules: &CheckedModules) -> Vec<(&'static str, Module)> {
    let mut stems = BTreeSet::new();
    for (_, _, _, module) in modules {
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
                continue; // native/ported leave the Sema package graph
            }
            if let Some(stem) = visibility::stdlib_stem(path) {
                stems.insert(stem.to_string());
            }
        }
    }
    // §5.46: a project module of the same stem shadows the shipped one, so the
    // stdlib module is not the one that loads and must not be consulted by any
    // pass. Applying that here keeps one place deciding it for both consumers.
    let project: BTreeSet<&str> = modules.iter().map(|(name, ..)| name.as_str()).collect();
    crate::stdlib::STDLIB
        .iter()
        .filter(|(stem, _)| stems.contains(*stem) && !project.contains(*stem))
        .filter_map(|(stem, source)| Some((*stem, parser::parse(source).ok()?)))
        .collect()
}

/// Cross-module import resolution and visibility (§5.18): every name a module
/// imports must be part of the target's public surface, `x.N` through a
/// namespace alias obeys the same rule, and the import graph must be acyclic.
///
/// The embedded stdlib is not on disk, so it is never one of `modules` — but
/// the loader does resolve `std.…` imports against it and does enforce §5.18
/// there, so a project importing a private stdlib name used to pass `check`
/// and die at load. Its public *surface* therefore joins the lookup table
/// below. Nothing else does: stdlib modules stay out of `modules`, so no
/// per-file pass reads their bodies, no diagnostic can be attributed to a file
/// the user did not write, and they are never nodes of the import graph.
///
/// Imports that leave the project by any other route — installed packages and
/// `native`/`ported` membranes — still resolve to no surface here and are
/// checked at load time, where the full package graph is in view.
fn import_visibility(
    root: &Path,
    modules: &CheckedModules,
    stdlib: &[(&'static str, Module)],
    diags: &mut Vec<Diagnostic>,
) {
    let surfaces: BTreeMap<&str, ModuleSurface> = modules
        .iter()
        .map(|(name, _, _, module)| (name.as_str(), visibility::surface(module)))
        .collect();
    // Shadowed stems are already gone (`imported_stdlib_modules`), so every
    // entry here is a module the loader would really bind.
    let stdlib: BTreeMap<&str, ModuleSurface> = stdlib
        .iter()
        .map(|(stem, module)| (*stem, visibility::surface(module)))
        .collect();
    let project_package = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app")
        .replace('-', "_");
    // A module grouped into a subfolder keeps its folder-qualified id but stays
    // importable by its bare stem when that stem is unambiguous (D80).
    let mut candidates = BTreeMap::<&str, Vec<&str>>::new();
    for name in surfaces.keys().filter(|name| name.contains('.')) {
        if let Some(stem) = name.rsplit('.').next() {
            candidates.entry(stem).or_default().push(name);
        }
    }
    let short_aliases: BTreeMap<&str, &str> = candidates
        .into_iter()
        .filter_map(|(stem, found)| match found.as_slice() {
            [only] if !surfaces.contains_key(stem) => Some((stem, *only)),
            _ => None,
        })
        .collect();

    let mut graph = visibility::ImportGraph::new();
    for (name, file, src, module) in modules {
        let mut imports = BTreeSet::new();
        let mut namespaces = BTreeMap::new();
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
            if membrane.is_foreign() {
                continue; // native/ported enter through a membrane, not the package graph
            }
            let Some((source, surface)) =
                resolve_surface(path, &project_package, &surfaces, &short_aliases, &stdlib)
            else {
                continue;
            };
            // Only project modules are graph nodes: the stdlib is a leaf of the
            // package graph here, and cycle detection stays a project question.
            if surfaces.contains_key(source) {
                imports.insert(source.to_string());
            }
            let Some(names) = names else {
                // `import a.b [as x]` — members are checked at each use site.
                if let Some(bind) = alias.as_ref().or_else(|| path.last()) {
                    namespaces.insert(bind.clone(), (source, surface));
                }
                continue;
            };
            for (imported, _) in names {
                // A private name and a missing one are different mistakes: one
                // is a visibility fix, the other a typo.
                let message = if surface.public.contains(imported) {
                    continue;
                } else if surface.is_private(imported) {
                    visibility::private_import_error(imported, source)
                } else {
                    format!("`{imported}` is not exported by module `{source}`")
                };
                diags.push(Diagnostic::new(file, src, decl.span, message));
            }
        }
        namespace_members(file, src, module, &namespaces, diags);
        graph.insert(name.clone(), imports);
    }

    let Some(cycle) = visibility::find_import_cycle(&graph) else {
        return;
    };
    // Anchor the cycle on the import that closes it in the first module named,
    // so the diagnostic points at an edge the author can actually cut.
    let Some((_, file, src, module)) = modules.iter().find(|(name, ..)| *name == cycle[0]) else {
        return;
    };
    let closing = module.decls.iter().find(|decl| {
        let DeclKind::Import {
            module: path,
            membrane,
            ..
        } = &decl.kind
        else {
            return false;
        };
        !membrane.is_foreign()
            && resolve_module(path, &project_package, &surfaces, &short_aliases)
                == cycle.get(1).map(String::as_str)
    });
    let span = closing.map_or(Span::dummy(), |decl| decl.span);
    diags.push(Diagnostic::new(
        file,
        src,
        span,
        visibility::import_cycle_error(&cycle),
    ));
}

/// Resolve an import path to a module of this project, or `None` when it names
/// something outside it.
fn resolve_module<'a>(
    path: &[String],
    project_package: &str,
    surfaces: &BTreeMap<&'a str, ModuleSurface>,
    short_aliases: &BTreeMap<&'a str, &'a str>,
) -> Option<&'a str> {
    // The package name is the import root, so `pkg.a.b` and `a.b` are the same
    // module (§5.18).
    let qualified = match path.split_first() {
        Some((head, rest)) if head == project_package => rest.join("."),
        _ => path.join("."),
    };
    surfaces
        .get_key_value(qualified.as_str())
        .map(|(name, _)| *name)
        .or_else(|| short_aliases.get(qualified.as_str()).copied())
        .or_else(|| {
            let leaf = path.last()?.as_str();
            surfaces.get_key_value(leaf).map(|(name, _)| *name)
        })
}

/// The module an import path names, paired with the public surface `check`
/// holds it to: a module of this project, or — for an explicit `std.<stem>`
/// path — the embedded stdlib module the loader would bind.
///
/// Project modules are tried first, which is exactly §5.46's shadowing rule:
/// `src/json.sema` wins over `std.json`. `std.…` is the only form that is
/// unambiguous from here — `loader::import_source` resolves it before it
/// consults the installed-package alias table, which `check` does not build.
/// A *bare* stem is therefore left unresolved, as it always was: it may name
/// an installed package that outranks the stdlib at load time, and guessing
/// would trade this blind spot for a false positive.
fn resolve_surface<'s>(
    path: &[String],
    project_package: &str,
    surfaces: &'s BTreeMap<&'s str, ModuleSurface>,
    short_aliases: &BTreeMap<&'s str, &'s str>,
    stdlib: &'s BTreeMap<&'s str, ModuleSurface>,
) -> Option<(&'s str, &'s ModuleSurface)> {
    if let Some(name) = resolve_module(path, project_package, surfaces, short_aliases) {
        return Some((name, &surfaces[name]));
    }
    stdlib
        .get_key_value(visibility::stdlib_stem(path)?)
        .map(|(stem, surface)| (*stem, surface))
}

/// `import a.b as x` then `x.N`: the member must be part of `a.b`'s public
/// surface, the same rule `from a.b import N` obeys (§5.18).
///
/// Only the module-private case is reported. An *unknown* member is left
/// alone: a namespace handle also exposes bindings a module's top level
/// creates while it runs, which no static surface can enumerate.
fn namespace_members(
    file: &str,
    src: &str,
    module: &Module,
    namespaces: &BTreeMap<String, (&str, &ModuleSurface)>,
    diags: &mut Vec<Diagnostic>,
) {
    if namespaces.is_empty() {
        return;
    }
    let live: BTreeSet<&str> = namespaces.keys().map(String::as_str).collect();
    let mut report = |namespace: &str, name: &str, span: Span| {
        let (source, surface) = namespaces[namespace];
        if surface.is_private(name) {
            diags.push(Diagnostic::new(
                file,
                src,
                span,
                visibility::private_member_error(namespace, name, source),
            ));
        }
    };
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def) => scan_fn(def, &live, &mut report),
            DeclKind::Agent(agent) => scan_fn(&agent.callable, &live, &mut report),
            DeclKind::Circuit(circuit) => scan_fn(&circuit.callable, &live, &mut report),
            DeclKind::Struct(decl) => {
                // Field defaults and `where` clauses are expressions too.
                for expr in decl.fields.iter().filter_map(|f| f.default.as_ref()) {
                    scan_expr(expr, &live, &mut report);
                }
                for expr in decl.fields.iter().filter_map(|f| f.where_.as_ref()) {
                    scan_expr(expr, &live, &mut report);
                }
                scan_scope(&decl.items, &live, &mut report)
            }
            DeclKind::Enum(decl) => {
                for expr in decl
                    .variants
                    .iter()
                    .flat_map(|variant| &variant.params)
                    .filter_map(|param| param.default.as_ref())
                {
                    scan_expr(expr, &live, &mut report);
                }
                scan_scope(&decl.items, &live, &mut report)
            }
            DeclKind::Trait(decl) | DeclKind::Suite(decl) => {
                // A service's `at <endpoint>` head is an expression.
                if let Some(at) = &decl.at {
                    scan_expr(at, &live, &mut report);
                }
                scan_scope(&decl.body, &live, &mut report)
            }
            DeclKind::Impl(decl) => scan_scope(&decl.items, &live, &mut report),
            DeclKind::Bridge(decl) => scan_scope(&decl.items, &live, &mut report),
            DeclKind::Operator(decl) => scan_scope(&decl.body, &live, &mut report),
            DeclKind::Test { body, .. } => scan_scope(body, &live, &mut report),
            DeclKind::Stmt(stmt) => scan_scope(std::slice::from_ref(stmt), &live, &mut report),
            _ => {}
        }
    }
}

/// A function body is a scope that also binds the parameters. Decorator
/// arguments and parameter defaults are evaluated outside that scope, so they
/// are scanned against the enclosing alias set.
fn scan_fn(def: &FnDef, live: &BTreeSet<&str>, report: &mut impl FnMut(&str, &str, Span)) {
    for args in def.decorators.iter().filter_map(|d| d.args.as_ref()) {
        for expr in args.args.iter().chain(args.kwargs.iter().map(|(_, e)| e)) {
            scan_expr(expr, live, report);
        }
    }
    for expr in def.params.iter().filter_map(|param| param.default.as_ref()) {
        scan_expr(expr, live, report);
    }
    let inner = live
        .iter()
        .copied()
        .filter(|alias| !def.params.iter().any(|param| param.name == *alias))
        .collect();
    scan_scope(&def.body, &inner, report);
}

/// Report every `alias.member` inside one expression tree.
fn scan_expr(expr: &Expr, live: &BTreeSet<&str>, report: &mut impl FnMut(&str, &str, Span)) {
    crate::totality::walk_expr(expr, &mut |expr| {
        let ExprKind::Attr { obj, name } = &expr.kind else {
            return;
        };
        let ExprKind::Name(namespace) = &obj.kind else {
            return;
        };
        if live.contains(namespace.as_str()) {
            report(namespace, name, expr.span);
        }
    });
}

/// Report `alias.member` uses of the namespace aliases still live in this
/// scope. A scope that rebinds an alias name drops it, and each nested `def`
/// is scanned as its own scope, so one function's local never suppresses the
/// check in a sibling.
fn scan_scope(block: &[Stmt], live: &BTreeSet<&str>, report: &mut impl FnMut(&str, &str, Span)) {
    let live: BTreeSet<&str> = live
        .iter()
        .copied()
        .filter(|alias| {
            !block.iter().any(|stmt| {
                !matches!(&stmt.kind, StmtKind::Def(_))
                    && crate::typecheck::stmt_binds_name(stmt, alias)
            })
        })
        .collect();
    if live.is_empty() {
        return;
    }
    for stmt in block {
        if let StmtKind::Def(def) = &stmt.kind {
            scan_fn(def, &live, report);
            continue;
        }
        crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
            let ExprKind::Attr { obj, name } = &expr.kind else {
                return;
            };
            let ExprKind::Name(namespace) = &obj.kind else {
                return;
            };
            if live.contains(namespace.as_str()) {
                report(namespace, name, expr.span);
            }
        });
        for inner in nested_blocks(stmt) {
            scan_scope(inner, &live, report);
        }
    }
}

/// The sub-blocks a compound statement owns, excluding `def` bodies — those
/// are separate scopes handled by [`scan_fn`].
fn nested_blocks(stmt: &Stmt) -> Vec<&Block> {
    match &stmt.kind {
        StmtKind::If { arms, else_ } => arms.iter().map(|(_, block)| block).chain(else_).collect(),
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => vec![body],
        StmtKind::Match { arms, .. } => arms.iter().map(|arm| &arm.body).collect(),
        StmtKind::Expect { body, excepts, .. } => std::iter::once(body)
            .chain(excepts.iter().map(|arm| &arm.body))
            .collect(),
        StmtKind::Directive {
            body: Some(body), ..
        } => vec![body],
        _ => Vec::new(),
    }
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
                check_bridge_exposed_bodies(&bridge.items, file, src, diags);
                if let Err(error) = crate::interop::bridge_request_timeout(bridge) {
                    diags.push(Diagnostic::new(file, src, error.span, error.message));
                }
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
            } if name == &Directive::Expose => {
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
            } if name == &Directive::Scope => collect_result_bindings(body, bindings),
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == &Directive::Supervise => {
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
            } if name == &Directive::Scope => collect_executable_requires(body, requires),
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == &Directive::Supervise => {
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
            if matches!(
                name,
                Directive::Restart | Directive::Fallback | Directive::Heal | Directive::OnError
            )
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

/// Warn on directive-shaped statements in an executable body that no runtime
/// handler recognizes — surfacing the permissive parser's silent-no-op footgun
/// (§5.9). Every body the interpreter actually executes is walked: `def`,
/// `provide` (a `def` under another head), `agent`, `circuit`, and `test`.
/// A `test` body is executed by `sema check`/`assure`, so an inert directive
/// there is a *silently unverified claim* — `assert x == y` parses, journals a
/// directive, and asserts nothing. Suite bodies (policy/container/collector/
/// monitor/template/…) are declarative config, not executed statement streams,
/// and stay out.
fn unrecognized_directives(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def) => {
                check_dir_block(&def.body, file, src, DirCtx::Plain, diags)
            }
            DeclKind::Agent(agent) => {
                check_dir_block(&agent.callable.body, file, src, DirCtx::Plain, diags)
            }
            DeclKind::Circuit(circuit) => {
                check_dir_block(&circuit.callable.body, file, src, DirCtx::Plain, diags)
            }
            DeclKind::Test { body, .. } => check_dir_block(body, file, src, DirCtx::Plain, diags),
            _ => {}
        }
    }
}

/// The enclosing directive while walking a body. A parent-consumed clause is
/// only effective under the construct that reads it: `var`/`constraint` under
/// `solve:`, the recovery clauses under `supervise:`/`heal:`. Standing alone in
/// a def body they parse, check clean, and do nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DirCtx {
    Plain,
    Solve,
    Supervise,
    Heal,
}

impl DirCtx {
    fn in_heal(self) -> bool {
        self == DirCtx::Heal
    }

    /// The context a parent-consumed clause requires, when it has exactly one.
    /// Clauses read by several constructs (`budget`, `use`, `repair`,
    /// `differential`, `on`, `handle`) are deliberately absent.
    fn required_for(name: &Directive) -> Option<&'static str> {
        match name {
            Directive::Var | Directive::Constraint => Some("solve:"),
            Directive::Restart | Directive::Fallback => Some("supervise:"),
            Directive::Heal => Some("supervise:"),
            _ => None,
        }
    }

    fn satisfies(self, requirement: &str) -> bool {
        match requirement {
            "solve:" => self == DirCtx::Solve,
            "supervise:" => matches!(self, DirCtx::Supervise | DirCtx::Heal),
            _ => true,
        }
    }
}

fn check_dir_block(
    block: &[Stmt],
    file: &str,
    src: &str,
    ctx: DirCtx,
    diags: &mut Vec<Diagnostic>,
) {
    for stmt in block {
        check_dir_stmt(stmt, file, src, ctx, diags);
    }
}

fn check_dir_stmt(stmt: &Stmt, file: &str, src: &str, ctx: DirCtx, diags: &mut Vec<Diagnostic>) {
    match &stmt.kind {
        StmtKind::Directive {
            name, kwargs, body, ..
        } => {
            // `Directive::in_def_body` is the one definition of what may legally
            // appear here; anything else parses into an inert directive with no
            // runtime effect, which is the §5.9 silent-no-op footgun.
            if !name.in_def_body() {
                diags.push(Diagnostic::warn(
                    file,
                    src,
                    stmt.span,
                    format!("unrecognized statement `{name}` — parsed but ignored at runtime (no effect); likely a typo or a misplaced clause"),
                ));
            } else if let Some(requirement) = DirCtx::required_for(name) {
                // Classified `Clause`: effective only under the construct that
                // reads it. Alone in a def body the runtime just journals it.
                if !ctx.satisfies(requirement) {
                    diags.push(Diagnostic::warn(
                        file,
                        src,
                        stmt.span,
                        format!("`{name}` is a `{requirement}` clause — outside that block it is parsed but ignored at runtime (no effect)"),
                    ));
                }
            }
            // Honesty warnings for accepted-but-partial clauses (§5.11):
            // `rollout` has semantics (journaled stages) only inside `heal:`;
            // `restart window=` and `heal window=`/`scope=` are recorded in
            // the journal but not enforced yet. `heal budget=` IS enforced.
            match name {
                Directive::Rollout if !ctx.in_heal() => diags.push(Diagnostic::warn(
                    file,
                    src,
                    stmt.span,
                    "`rollout` stages are recorded only inside a `heal:` block; here it is parsed but ignored — move it under `heal:`".to_string(),
                )),
                Directive::Restart if kwargs.iter().any(|(k, _)| k == "window") => {
                    diags.push(Diagnostic::warn(
                        file,
                        src,
                        stmt.span,
                        "`restart window=` is recorded in the journal but not enforced yet (§5.11 target); only `limit=` bounds the retries".to_string(),
                    ))
                }
                Directive::Heal => {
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
                let inner = match name {
                    Directive::Heal => DirCtx::Heal,
                    Directive::Supervise => DirCtx::Supervise,
                    Directive::Solve => DirCtx::Solve,
                    _ => ctx,
                };
                check_dir_block(b, file, src, inner, diags);
            }
        }
        StmtKind::If { arms, else_ } => {
            for (_, b) in arms {
                check_dir_block(b, file, src, ctx, diags);
            }
            if let Some(b) = else_ {
                check_dir_block(b, file, src, ctx, diags);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => check_dir_block(body, file, src, ctx, diags),
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                check_dir_block(&arm.body, file, src, ctx, diags);
            }
        }
        StmtKind::Expect { body, excepts, .. } => {
            check_dir_block(body, file, src, ctx, diags);
            for ex in excepts {
                check_dir_block(&ex.body, file, src, ctx, diags);
            }
        }
        // A nested callable runs on its own, so it does not inherit the
        // enclosing `solve:`/`supervise:` — a `var` in here is unowned.
        StmtKind::Def(f) => check_dir_block(&f.body, file, src, DirCtx::Plain, diags),
        _ => {}
    }
}

/// §3.6: which callables still owe a human-written `!{...}` row.
///
/// An omitted row is *inferred* (`crate::effect_infer`), so demanding one on
/// every callable would be demanding a token that says nothing — which is how
/// 80% of the corpus ended up carrying `!{}`. A row is required only where the
/// omission actually hides something:
///
/// * the inferred row is non-empty — a real capability boundary a human should
///   own and a reviewer should see at the signature;
/// * the callable is part of the module's public surface (§5.18) — the row is
///   part of a contract other modules depend on, so it cannot be re-derived
///   from a body they never read;
/// * inference could not determine the row — what cannot be proven degrades to
///   *annotation required*, never to pure.
///
/// A module-private callable with a provably empty row needs no annotation.
fn effect_rows(
    file: &str,
    src: &str,
    module: &Module,
    base_grade: Grade,
    effects: &EffectSummary,
    index: usize,
    diags: &mut Vec<Diagnostic>,
) {
    for (def, public) in crate::visibility::callables(module) {
        let grade = function_grade(def, base_grade);
        // Exempt from the explicit-row requirement: interface signatures
        // (row lives on the `impl`), `simulate`/`by` model-backed defs (row
        // derived from the body, §5.22), and `ported def ... from "..."` (row
        // derived from the differential-tested port, INTEROP).
        if def.sig_only || def.simulate || def.by.is_some() || def.from.is_some() {
            continue;
        }
        match &def.effects {
            EffectRow::Wildcard(_) => {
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
            EffectRow::Inferred if grade.requires_explicit_rows() => {
                if let Some(reason) =
                    crate::effect_infer::required_row_reason(effects.row(index, def.span), public)
                {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "`{}()` has no effect row; `assure {}` requires an explicit `!{{...}}` here because {reason}",
                            def.name,
                            grade.label()
                        ),
                    ));
                }
            }
            // A declared row *wider* than the inferred one is left alone. It is
            // often a deliberate capability ceiling, and on the real corpus the
            // warning is noise: 39 of 30 projects' module-private defs would
            // fire, 12 of them `bridge`-exposed bodies whose foreign demand
            // inference cannot see at all — so the fix-it would tell the author
            // to delete a load-bearing row.
            EffectRow::Inferred | EffectRow::Declared(_) => {}
        }
    }
}

/// §3.1: the return-type rules a single module can decide on its own.
///
/// A `def` that omits `-> T` has its return type inferred from its body, which
/// is a whole-project job and lives in `crate::typecheck`. Two of the rules
/// need nothing but this module, though — an exported name has no body worth
/// reading because the annotation is the contract, and a generator's return
/// type is not what its body yields — so they are reported here for the
/// single-file view, which runs no type checking at all. `check_project` takes
/// every return-type diagnostic from the type checker instead, so nothing is
/// reported twice.
fn exported_return_types(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    use crate::return_inference::{classify, required_message, Inferability};

    let surface = visibility::surface(module);
    for decl in &module.decls {
        let DeclKind::Def(def) = &decl.kind else {
            continue;
        };
        if def.ret.is_some() {
            continue;
        }
        if let Inferability::Required(reason) = classify(def, surface.public.contains(&def.name)) {
            diags.push(Diagnostic::new(
                file,
                src,
                def.span,
                required_message(&def.name, reason),
            ));
        }
    }
}

/// Warn on effect-row entries that look like typos of built-in capabilities, as
/// judged by the one effect vocabulary (`effects::classify`): an unknown
/// namespace one edit away from a built-in, an unknown operation on a built-in
/// namespace, or an operation on a namespace that has none. Genuinely custom
/// capabilities (distinct names, e.g. `mysql.query`) pass silently — the row
/// vocabulary is open by design (§3.6 "Custom capabilities"), so this check only
/// catches near-misses that would become silently-inert custom markers.
fn effect_row_typos(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for (def, _) in crate::visibility::callables(module) {
        // Only a spelled-out row can carry a typo: an omitted row names nothing
        // and the wildcard names everything, neither by a misspellable path.
        for effect in def.effects.effects() {
            let path = effect.path.join(".");
            let message = match effects::classify(&path) {
                RowVerdict::Accepted => continue,
                RowVerdict::UnknownOp { ns, canonical } => format!(
                    "effect `{path}` in `{}()` names an unknown operation on the built-in namespace `{ns}` (canonical: {}) — nothing checks this authority; likely a typo",
                    def.name,
                    canonical.join(", ")
                ),
                RowVerdict::AtomicWithOp { ns } => format!(
                    "effect `{path}` in `{}()` qualifies the built-in namespace `{ns}`, which authorises no operations — nothing checks this authority; write `!{{{ns}}}`",
                    def.name
                ),
                RowVerdict::NamespaceTypo { builtin } => format!(
                    "effect namespace `{}` in `{}()` is one edit away from the built-in `{builtin}` — likely a typo (custom capability names are allowed; pick a distinct name to silence this)",
                    effect.path.first().map(String::as_str).unwrap_or(""),
                    def.name
                ),
            };
            diags.push(Diagnostic::warn(file, src, effect.span, message));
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
            DeclKind::Suite(service) if service.kw == SuiteKind::Service => Some(&service.body),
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
            DeclKind::Suite(suite)
                if matches!(suite.kw, SuiteKind::Policy | SuiteKind::Container) =>
            {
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
        if s.kw != SuiteKind::Policy {
            continue;
        }
        let policy = crate::loader::parse_policy(s);
        if let Err(message) = crate::loader::verify_policy_examples(&policy) {
            diags.push(Diagnostic::new(file, src, decl.span, message));
        }
    }
}

/// The only shape the Lean adapter accepts: one unindented top-level
/// declaration per line (`lean::verified_fragment`).
const LEAN_DECL_PREFIX: &str = "theorem ";

/// Every `theorem` must elaborate to the bounded Lean 4 fragment before it can
/// ever be checked (LANGUAGE D109). Elaboration is pure and spawns no process,
/// so `sema check` runs it here: a construct the fragment cannot express is
/// reported at its own span now, instead of as an opaque kernel failure later.
///
/// Producer/checker split, as in `sema-math`'s proof pipeline: the elaborator
/// is the producer and this pass is the checker, so the output invariants are
/// re-derived here rather than taken on the producer's word.
fn theorem_elaboration(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for decl in &module.decls {
        let DeclKind::Theorem(theorem) = &decl.kind else {
            continue;
        };
        match crate::lean::elaborate::elaborate(theorem) {
            Ok(lean) => {
                if lean.source.contains('\n') || !lean.source.starts_with(LEAN_DECL_PREFIX) {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        decl.span,
                        format!(
                            "elaborated Lean for theorem `{}` (discharged `{}`) is not a single top-level declaration: {}",
                            lean.name, lean.tactic, lean.source
                        ),
                    ));
                }
            }
            Err(error) => diags.push(Diagnostic::new(file, src, error.span, error.message)),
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
        // Two theorems of one name would elaborate to two `theorem foo` lines,
        // which Lean rejects; catch the collision in Sema instead.
        DeclKind::Theorem(theorem) => theorem.name.clone(),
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
    /// Declared return type of each method that annotates one, canonicalised.
    /// Lets trait-law validation reject `law l: compare(a, a)` — a property
    /// whose whole value is an `int` — with certainty.
    returns: BTreeMap<String, String>,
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
            let mut returns = BTreeMap::new();
            for stmt in &t.body {
                if let StmtKind::Def(d) = &stmt.kind {
                    if d.sig_only {
                        required.insert(d.name.clone());
                    } else {
                        provided.insert(d.name.clone());
                    }
                    if let Some(ret) = &d.ret {
                        returns.insert(d.name.clone(), ret.canonical());
                    }
                }
            }
            map.insert(
                t.name.clone(),
                TraitSpec {
                    supertraits: t.on.clone().unwrap_or_default(),
                    required,
                    provided,
                    returns,
                },
            );
        }
    }
    map
}

/// The declared return type of `method` on `trait_name` or any of its
/// transitive supertraits, canonicalised. The nearest declaration wins.
fn trait_method_return(
    trait_name: &str,
    method: &str,
    traits: &BTreeMap<String, TraitSpec>,
) -> Option<String> {
    let mut seen = BTreeSet::new();
    let mut queue = vec![trait_name.to_string()];
    while let Some(name) = queue.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let Some(spec) = traits.get(&name) else {
            continue;
        };
        if let Some(ret) = spec.returns.get(method) {
            return Some(ret.clone());
        }
        queue.extend(spec.supertraits.iter().cloned());
    }
    None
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
                // Law well-formedness is local to the trait body, so it holds
                // in the single-file view too (§3.9).
                crate::trait_law::validate(
                    &t.body,
                    &t.name,
                    &|method| trait_method_return(&t.name, method, traits),
                    &mut |span, message| diags.push(Diagnostic::new(file, src, span, message)),
                );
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
                if def.effects.is_declared() {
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
                        StmtKind::Directive { name, .. }
                            if matches!(name, Directive::Use | Directive::Budget) => {}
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
                        .effects()
                        .iter()
                        .any(|e| e.path.join(".") == "agent.spawn");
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
                if name == &Directive::Budget && kwargs.iter().any(|(name, _)| name == key)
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

    /// `sema check` elaborates every `theorem` without spawning Lean, so an
    /// untranslatable construct is a diagnostic at its own span.
    #[test]
    fn theorem_outside_the_lean_fragment_is_a_static_error() {
        let diagnostics =
            diagnostics("theorem witness(n: int):\n    ∃ i ∈ int : i > n\n\ndef main() -> int !{}:\n    return 1\n");
        let found = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("existentials"))
            .expect("existential rejection");
        assert_eq!(found.severity, Severity::Error);
        // Span points at the quantifier on line 2, not at the declaration head.
        assert_eq!(found.line, 2);
        assert!(diagnostics
            .iter()
            .all(|diagnostic| !diagnostic.message.contains("has no member")));
    }

    #[test]
    fn translatable_theorems_pass_check_cleanly() {
        let diagnostics = diagnostics(
            "theorem succ_bound(x: int, y: int):\n    x < y ⟹ x + 1 ≤ y\n\ndef main() -> int !{}:\n    return 1\n",
        );
        assert!(diagnostics.is_empty(), "{:?}", diagnostics[0].message);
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
    fn inert_directives_inside_test_bodies_are_flagged() {
        // A `test` body is executed, so an inert directive there is a silently
        // unverified claim: `assert x == y` parses as a generic directive,
        // journals a name, and asserts nothing. `ensure` is the real construct.
        let source =
            "def one() -> int !{}:\n    return 1\n\ntest \"one is one\":\n    assert one() == 1\n";
        let messages: Vec<String> = diagnostics(source)
            .iter()
            .map(|d| d.message.clone())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("unrecognized") && m.contains("`assert`")),
            "an inert `assert` in a test body must be flagged: {messages:?}"
        );
        // The real construct stays clean.
        let fixed =
            "def one() -> int !{}:\n    return 1\n\ntest \"one is one\":\n    ensure one() == 1\n";
        assert!(
            !diagnostics(fixed)
                .iter()
                .any(|d| d.message.contains("unrecognized")),
            "`ensure` in a test body must not warn"
        );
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

    #[test]
    fn builtin_effect_rows_do_not_warn_end_to_end() {
        // Regressions from the three drifted vocabulary copies: `random` has no
        // operations (it was read as an unknown namespace and matched itself),
        // and `event.subscribe` is auto-granted by the governor (it was missing
        // from the checker's copy of the `event` operations).
        let rows = "def f() -> int !{random}:\n    return 1\n\ndef g() -> int !{event.subscribe}:\n    return 2\n\ndef h() -> int !{clock, clock.read}:\n    return 3\n";
        let complaints: Vec<String> = diagnostics(rows)
            .iter()
            .map(|d| d.message.clone())
            .filter(|m| m.contains("typo") || m.contains("authorises no operations"))
            .collect();
        assert!(
            complaints.is_empty(),
            "built-in effect rows must be clean: {complaints:?}"
        );
    }
}
