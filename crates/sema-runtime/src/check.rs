//! Static checks that don't require execution: parse errors, name resolution
//! (undefined names, unknown types, immutable rebinding — `crate::resolve`),
//! duplicate top-level definitions, imports that reference a name a sibling
//! module doesn't export, effect-row discipline, and the whole-project type
//! checker. A single file and a whole project run the same passes; a file
//! simply has fewer modules in view.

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

/// Check a single file. Runs exactly the passes `check_project` runs, over a
/// one-module view: sibling modules are not in view, so a name imported from
/// one is bound but not inspected, and nothing is reported about it.
pub fn check_file(path: &Path) -> Vec<Diagnostic> {
    let file = path.display().to_string();
    let root = enclosing_root(path);
    let lint_options = match root
        .as_deref()
        .map(crate::loader::static_lint_options)
        .transpose()
    {
        Ok(options) => options.unwrap_or_default(),
        Err(error) => {
            return vec![Diagnostic::new(
                &root.unwrap().join("sema.toml").display().to_string(),
                "",
                Span::dummy(),
                error,
            )]
        }
    };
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
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("main")
        .to_string();
    let package = enclosing_package(path);
    let capabilities = model_capabilities(enclosing_root(path).as_deref());
    let mut diags = Vec::new();
    let modules = vec![(name, file, src, module)];
    let native_origins = root
        .as_deref()
        .and_then(|root| {
            crate::loader::static_catalog(root, &BTreeMap::new(), &mut Default::default()).ok()
        })
        .map(|catalog| {
            catalog
                .sources
                .into_iter()
                .filter(|source| source.kind == "stdlib")
                .map(|source| source.name)
                .collect()
        });
    check_modules(
        &package,
        &modules,
        Grade::Bronze,
        &capabilities,
        native_origins.as_ref(),
        &mut diags,
    );
    enforce_lint(
        &modules[0].1,
        &modules[0].2,
        &modules[0].3,
        &lint_options,
        &mut diags,
    );
    diags
}

/// The package name a lone file's imports are rooted at: its enclosing manifest
/// or manifestless `src`/`tests` project, matching the directory loader.
fn enclosing_package(path: &Path) -> String {
    enclosing_root(path).map_or_else(|| "app".to_string(), |root| package_of(&root))
}

/// Prefer an enclosing manifest; otherwise use the nearest source-tree root.
fn enclosing_root(path: &Path) -> Option<std::path::PathBuf> {
    let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    absolute
        .ancestors()
        .skip(1)
        .find(|dir| dir.join("sema.toml").is_file())
        .or_else(|| {
            absolute
                .ancestors()
                .skip(1)
                .find(|dir| {
                    matches!(
                        dir.file_name().and_then(|name| name.to_str()),
                        Some("src" | "tests")
                    )
                })
                .and_then(Path::parent)
        })
        .map(Path::to_path_buf)
}

/// The capabilities `by models.<cap>` may name (D151): the runtime's known
/// capabilities plus every `[models]` key the project configures.
fn model_capabilities(root: Option<&Path>) -> BTreeSet<String> {
    root.and_then(|root| crate::config::static_values(root).ok())
        .unwrap_or_default()
        .into_keys()
        .filter_map(|key| key.strip_prefix("models.").map(str::to_owned))
        .collect()
}

fn package_of(root: &Path) -> String {
    root.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("app")
        .replace('-', "_")
}

/// Check a whole project: every module under the root, in one view.
pub fn check_project(root: &Path) -> Result<Vec<Diagnostic>, String> {
    let catalog = crate::loader::static_catalog(root, &BTreeMap::new(), &mut Default::default())?;
    let mut diagnostics = analyze_catalog(&catalog)?.diagnostics;
    if catalog.lint_options.enforce {
        for source in &catalog.sources {
            if !matches!(source.kind, "project" | "test") {
                continue;
            }
            let Some(module) = &source.module else {
                continue;
            };
            let file = source
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            enforce_lint(
                &file,
                &source.text,
                module,
                &catalog.lint_options,
                &mut diagnostics,
            );
        }
    }
    Ok(diagnostics)
}

fn enforce_lint(
    file: &str,
    source: &str,
    module: &Module,
    options: &crate::lint::LintOptions,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !options.enforce {
        return;
    }
    for lint in crate::lint::lint_module(source, module, options) {
        if options.enforces(&lint) {
            diagnostics.push(Diagnostic::new(
                file,
                source,
                lint.span,
                format!("{}: {}", lint.code, lint.message),
            ));
        }
    }
}

/// Compiler-owned diagnostics and proven effect rows, without runtime loading.
pub struct StaticAnalysis {
    pub diagnostics: Vec<Diagnostic>,
    pub effects: BTreeMap<String, BTreeMap<u32, BTreeSet<String>>>,
}

pub fn analyze_catalog(catalog: &crate::loader::StaticCatalog) -> Result<StaticAnalysis, String> {
    let mut modules = Vec::new();
    let mut diagnostics = Vec::new();
    for source in &catalog.sources {
        if source.kind == "stdlib" {
            continue;
        }
        let file = source
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        if let Some((span, error)) = &source.error {
            diagnostics.push(Diagnostic::new(
                &file,
                &source.text,
                *span,
                format!("parse error: {error}"),
            ));
        }
        if let Some(ast) = &source.module {
            let mut ast = (**ast).clone();
            // Canonicalize installed compatibility aliases once, from the same
            // catalog that execution uses, before all existing compiler passes.
            for decl in &mut ast.decls {
                if let DeclKind::Import {
                    module,
                    names,
                    membrane,
                    ..
                } = &mut decl.kind
                {
                    if membrane.is_foreign() {
                        continue;
                    }
                    let target =
                        crate::loader::import_identity(module, &catalog.package, &catalog.aliases);
                    if !catalog.sources.iter().any(|source| source.name == target)
                        && !crate::loader::native_import(module, names.is_some())
                    {
                        diagnostics.push(Diagnostic::new(
                            &file,
                            &source.text,
                            decl.span,
                            format!("unresolved import '{}'", module.join(".")),
                        ));
                    }
                    if module.first().is_none_or(|s| s != "std") {
                        if let Some(provider) =
                            catalog.sources.iter().find(|source| source.name == target)
                        {
                            let physical = target.split('.').map(str::to_owned);
                            *module = if matches!(provider.kind, "project" | "test") {
                                std::iter::once(catalog.package.clone())
                                    .chain(physical)
                                    .collect()
                            } else {
                                physical.collect()
                            };
                        }
                    }
                }
            }
            modules.push((source.name.clone(), file, source.text.to_string(), ast));
        }
    }
    let native_origins = catalog
        .sources
        .iter()
        .filter(|source| source.kind == "stdlib")
        .map(|source| source.name.clone())
        .collect();
    let summary = check_modules(
        &catalog.package,
        &modules,
        manifest_grade(&catalog.root)?,
        &model_capabilities(Some(&catalog.root)),
        Some(&native_origins),
        &mut diagnostics,
    );
    let effects = modules
        .iter()
        .enumerate()
        .map(|(index, (name, _, _, _))| (name.clone(), summary.proven(index)))
        .collect();
    Ok(StaticAnalysis {
        diagnostics,
        effects,
    })
}

pub fn public_names(module: &Module) -> BTreeSet<String> {
    crate::visibility::surface(module).public
}

/// Supplemental imports for a caller which has already established embedded origin.
pub fn embedded_native_exports(
    stem: &str,
    module: &Module,
) -> BTreeMap<String, &'static crate::native_registry::NativeSignature> {
    crate::visibility::embedded_surface(stem, module).native
}

/// Completion over admitted static sources. Replaces only the edited syntax tree;
/// embedded provenance and installed aliases still come from the loader catalog.
pub fn native_completion<'a>(
    package: &str,
    aliases: &BTreeMap<String, String>,
    sources: impl Iterator<Item = &'a crate::loader::StaticSource>,
    current: &str,
    syntax: &Module,
    offset: u32,
    name: &str,
) -> Option<Vec<crate::MemberCompletion>> {
    let sources: Vec<_> = sources.collect();
    let mut owned = Vec::new();
    for source in &sources {
        if source.kind == "stdlib" || source.kind == "native" {
            continue;
        }
        let mut ast = if source.name == current {
            syntax.clone()
        } else if let Some(ast) = source.module.as_deref() {
            ast.clone()
        } else {
            // Omit the invalid AST, not its physical catalog entry: `sources`
            // below still resolves shadowed imports to this unavailable provider.
            continue;
        };
        for decl in &mut ast.decls {
            if let DeclKind::Import {
                module, membrane, ..
            } = &mut decl.kind
            {
                if membrane.is_foreign() || module.first().is_some_and(|s| s == "std") {
                    continue;
                }
                let identity = crate::loader::import_identity(module, package, aliases);
                if let Some(provider) = sources.iter().find(|s| s.name == identity) {
                    let path = identity.split('.').map(str::to_string);
                    *module = if matches!(provider.kind, "project" | "test") {
                        std::iter::once(package.to_string()).chain(path).collect()
                    } else {
                        path.collect()
                    };
                }
            }
        }
        owned.push((source.name.as_str(), ast));
    }
    let view: Vec<_> = owned.iter().map(|(name, ast)| (*name, ast)).collect();
    let embedded: Vec<_> = sources
        .iter()
        .filter(|s| s.kind == "stdlib")
        .filter_map(|s| Some((s.name.as_str(), s.module.as_deref()?)))
        .collect();
    let imports = resolved_import_names(package, &view, &embedded, None);
    let index = view.iter().position(|(name, _)| *name == current)?;
    crate::typecheck::native_completion_members(view[index].1, &imports[index], offset, name)
}

/// Standalone completion has no evidence that an imported source is embedded.
pub fn native_completion_standalone(
    syntax: &Module,
    offset: u32,
    name: &str,
) -> Option<Vec<crate::MemberCompletion>> {
    crate::typecheck::native_completion_members(syntax, &Default::default(), offset, name)
}

pub fn builtin_type_names() -> &'static [&'static str] {
    crate::builtin_types::BUILTIN_TYPES
}

pub fn with_shares_frame(head: &WithHead) -> bool {
    crate::resolve::shares_frame(head)
}

pub fn symbolic_decorator(name: &[String]) -> bool {
    name.len() == 1 && crate::decorator::SYMBOLIC_DECORATORS.contains(&name[0].as_str())
}

pub fn regex_capture_spans(source: &str) -> Vec<(String, Span)> {
    let Ok(regex) = crate::rex::compile(source) else {
        return Vec::new();
    };
    let offsets: Vec<_> = source
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(source.len()))
        .collect();
    regex
        .capture_spans()
        .into_iter()
        .filter_map(|(name, start, end)| {
            Some((
                name,
                Span::new(*offsets.get(start)? as u32, *offsets.get(end)? as u32),
            ))
        })
        .collect()
}

/// The one check pipeline. `modules` is everything in view — a whole project,
/// or one file — and every pass sees exactly that view.
fn check_modules(
    package: &str,
    modules: &CheckedModules,
    manifest_grade: Grade,
    capabilities: &BTreeSet<String>,
    native_origins: Option<&BTreeSet<String>>,
    diags: &mut Vec<Diagnostic>,
) -> EffectSummary {
    let mut grades: Vec<Grade> = Vec::new();
    for (_, file, src, module) in modules {
        duplicate_defs(file, src, module, diags);
        let grade = module_grade(file, src, module, manifest_grade, diags);
        grades.push(grade);
        agentic_declarations(file, src, module, diags);
        for (span, message) in crate::budget::validate_module(module) {
            diags.push(Diagnostic::new(file, src, span, message));
        }
        contract_positions(file, src, module, diags);
        decorator_contracts(file, src, module, diags);
        policy_examples(file, src, module, diags);
        theorem_elaboration(file, src, module, diags);
        effect_row_typos(file, src, module, diags);
        for (span, message) in crate::clauses::validate_module(module) {
            diags.push(Diagnostic::new(file, src, span, message));
        }
        crate::totality::verify_module(file, src, module, diags);
    }

    // Trait/conformance checking has the full view (§3.9): a trait in one
    // module can be implemented by a type in another. Stdlib modules the view
    // imports join it too — otherwise `struct T (Monoid)` against a
    // `std.algebra` trait reads as a conformance to an unknown trait and skips
    // every obligation, laws included. A module importing a project module
    // that is not in view (single-file mode) cannot know its traits, so an
    // unknown trait name is only reported when nothing is out of view.
    let project_mods: Vec<&Module> = modules.iter().map(|(_, _, _, m)| m).collect();
    let named_view: Vec<(&str, &Module)> = modules
        .iter()
        .map(|(name, _, _, module)| (name.as_str(), module))
        .collect();
    let mut imported_stdlib = imported_stdlib_modules(&named_view);
    let provenance_known = native_origins.is_some();
    if let Some(admitted) = native_origins {
        // Single-file checks may omit a sibling shadow from their checked view.
        // The catalog's actual providers still govern which stdlib facts apply.
        imported_stdlib.retain(|(stem, _)| admitted.contains(*stem));
    }
    let unknown_origins = BTreeSet::new();
    let native_origins = native_origins.unwrap_or(&unknown_origins);
    let mut trait_mods = project_mods.clone();
    trait_mods.extend(imported_stdlib.iter().map(|(_, module)| module));
    let traits = gather_traits(&trait_mods);
    let provided = gather_provided(&trait_mods);
    let full_view = !imports_out_of_view(package, modules);
    let mut monitor_view: Vec<(&str, &Module)> = modules
        .iter()
        .map(|(name, _, _, module)| (name.as_str(), module))
        .collect();
    monitor_view.extend(imported_stdlib.iter().map(|(name, module)| (*name, module)));
    let equation_scopes = equation_scopes(package, &monitor_view);
    for (module, span, message) in monitor_targets(package, &monitor_view, full_view).1 {
        if let Some((_, file, src, _)) = modules.iter().find(|(name, _, _, _)| name == &module) {
            diags.push(Diagnostic::new(file, src, span, message));
        }
    }
    for (_, file, src, module) in modules {
        conformance(file, src, module, &traits, &provided, full_view, diags);
    }

    // Name resolution (§3.8, D-1): undefined names, unknown types, and
    // immutable rebinding, per module against what that module can see.
    for (name, file, src, module) in modules {
        let math_names: BTreeSet<String> = equation_scopes
            .get(name)
            .into_iter()
            .flat_map(|scope| scope.keys().cloned())
            .collect();
        for (span, message) in
            crate::resolve::check_module(module, src, &trait_mods, full_view, &math_names)
        {
            diags.push(Diagnostic::new(file, src, span, message));
        }
    }

    // Static type checking (§3.1): conservative, whole-view — call arity,
    // struct fields, literal/return base mismatches, and quantity dimensions
    // (§5.55), only where certain. Findings come back per module (same order)
    // so each maps to its own file; stdlib modules stay out of this pass, which
    // reports against view files, and only lend the types of what is imported.
    let imports = imported_names(package, modules, &imported_stdlib, native_origins);
    let (per_module, effects) = crate::typecheck::check_and_infer(&project_mods, &imports);
    for ((_, file, src, _), findings) in modules.iter().zip(per_module) {
        for (span, msg) in findings {
            diags.push(Diagnostic::new(file, src, span, msg));
        }
    }

    // §3.6: which callables still owe an explicit row is decided from the same
    // whole-view inference, so it runs after the pass that produces it.
    for (index, ((_, file, src, module), grade)) in modules.iter().zip(&grades).enumerate() {
        effect_rows(file, src, module, *grade, &effects, index, diags);
    }
    budget_requirements(package, modules, &grades, &effects, diags);

    // D-4: `by X` resolves in its module's scope to a declared `model` (its
    // own or imported) or a known/configured `models.<capability>` seam.
    for (_, file, src, module) in modules {
        for (span, message) in
            crate::budget::by_bindings(module, &named_view, package, full_view, capabilities)
        {
            diags.push(Diagnostic::new(file, src, span, message));
        }
    }

    provider_collisions(modules, diags);

    // §5.28 "Native kernels": equations passed by name to a kernel-requiring
    // API (`math.kernel`, registered native engines) must be kernel-able.
    crate::kernel_check::check_modules(modules, diags);

    // Without admitted provenance, an incomplete synthetic stdlib surface cannot
    // prove that a named supplemental export is absent.
    import_visibility(
        package,
        modules,
        if provenance_known {
            &imported_stdlib
        } else {
            &[]
        },
        native_origins,
        diags,
    );
    effects
}

/// Whether some module imports a Sema module that is neither in view nor the
/// stdlib — i.e. this is a partial (single-file) view of a larger project.
fn imports_out_of_view(package: &str, modules: &CheckedModules) -> bool {
    let names: BTreeSet<&str> = modules.iter().map(|(name, ..)| name.as_str()).collect();
    modules.iter().any(|(_, _, _, module)| {
        module.decls.iter().any(|decl| {
            let DeclKind::Import {
                module: path,
                membrane,
                ..
            } = &decl.kind
            else {
                return false;
            };
            if membrane.is_foreign() || visibility::stdlib_stem(path).is_some() {
                return false;
            }
            let qualified = match path.split_first() {
                Some((head, rest)) if head == package => rest.join("."),
                _ => path.join("."),
            };
            let leaf = path.last().map(String::as_str).unwrap_or("");
            let ambient = path.len() == 1
                && (crate::prelude::NAMESPACES.contains(&leaf)
                    || crate::prelude::is_stdlib_module(leaf));
            !ambient && !names.contains(qualified.as_str()) && !names.contains(leaf)
        })
    })
}

type CheckedModules = [(String, String, String, Module)];

/// Parse the stdlib modules the project imports, paired with the stem they are
/// importable under.
///
/// Three passes need them: trait/conformance checking, so a project
/// implementing a `std.*` trait is held to its obligations; import resolution,
/// so a `std.*` import is held to the shipped module's public surface (§5.18)
/// at check time instead of only at load time; and type checking, which types
/// imported quantities (`from std.units import k_B`, §5.55). Only imported
/// stems are parsed:
/// the stdlib is twenty-odd modules and `check` runs on every keystroke through
/// the LSP. A stdlib module that fails to parse is skipped — that is a compiler
/// bug, not a diagnostic to hang on a user's file.
pub(crate) fn imported_stdlib_modules(modules: &[(&str, &Module)]) -> Vec<(&'static str, Module)> {
    let mut stems = BTreeSet::new();
    for (_, module) in modules {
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
            if let Some(stem) = visibility::stdlib_stem(path)
                .or_else(|| (path.len() == 1).then(|| path[0].as_str()))
            {
                stems.insert(stem.to_string());
            }
        }
    }
    // §5.46: a project module of the same stem shadows the shipped one, so the
    // stdlib module is not the one that loads and must not be consulted by any
    // pass. Applying that here keeps one place deciding it for both consumers.
    let project: BTreeSet<&str> = modules.iter().map(|(name, _)| *name).collect();
    crate::stdlib::STDLIB
        .iter()
        .filter(|(stem, _)| stems.contains(*stem) && !project.contains(*stem))
        .filter_map(|(stem, source)| Some((*stem, parser::parse(source).ok()?)))
        .collect()
}

/// What each module's `from M import N [as A]` binds, resolved the way the
/// loader resolves it — a project module first, then an explicit `std.<stem>`
/// path — to the module declaring `N`, so the type checker can type imported
/// quantity values and callables (§5.55) from their declarations.
/// Per-module equation aliases, resolved over the same physical import catalog.
pub(crate) fn equation_scopes(
    package: &str,
    modules: &[(&str, &Module)],
) -> BTreeMap<String, BTreeMap<String, (String, String)>> {
    let catalog: BTreeMap<&str, &Module> = modules.iter().copied().collect();
    let aliases = short_aliases(&catalog);
    let mut scopes: BTreeMap<String, BTreeMap<String, (String, String)>> = modules
        .iter()
        .map(|(module, ast)| {
            let own = ast
                .decls
                .iter()
                .filter_map(|decl| match &decl.kind {
                    DeclKind::Equation(def) => {
                        Some((def.name.clone(), (module.to_string(), def.name.clone())))
                    }
                    _ => None,
                })
                .collect();
            (module.to_string(), own)
        })
        .collect();
    // An acyclic graph has no import chain longer than its module count.
    for _ in 0..modules.len() {
        let mut additions = Vec::new();
        for (module, ast) in modules {
            for decl in &ast.decls {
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
                    continue;
                }
                let target = resolve_module(path, package, &catalog, &aliases).or_else(|| {
                    visibility::stdlib_stem(path).filter(|stem| catalog.contains_key(*stem))
                });
                let Some(target) = target else { continue };
                let exports = visibility::surface(catalog[target]);
                let Some(provider) = scopes.get(target) else {
                    continue;
                };
                match names {
                    Some(names) => {
                        for (name, alias) in names {
                            if exports.public.contains(name) {
                                if let Some(identity) = provider.get(name) {
                                    additions.push((
                                        module.to_string(),
                                        alias.as_ref().unwrap_or(name).clone(),
                                        identity.clone(),
                                    ));
                                }
                            }
                        }
                    }
                    None => {
                        let Some(root) = alias.as_ref().or_else(|| path.last()) else {
                            continue;
                        };
                        for (name, identity) in provider {
                            if exports.public.contains(name) {
                                additions.push((
                                    module.to_string(),
                                    format!("{root}.{name}"),
                                    identity.clone(),
                                ));
                            }
                        }
                    }
                }
            }
        }
        let mut changed = false;
        for (module, name, identity) in additions {
            let scope = scopes.get_mut(&module).expect("module equation scope");
            if !scope.contains_key(&name) {
                scope.insert(name, identity);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    scopes
}

/// Resolve monitor heads through the same module catalog and visibility surface
/// as imports. Callable identity is the defining module plus declaration span.
pub(crate) fn monitor_targets(
    package: &str,
    modules: &[(&str, &Module)],
    full_view: bool,
) -> (
    Vec<(String, String, String, u32)>,
    Vec<(String, Span, String)>,
) {
    fn resolve(
        package: &str,
        catalog: &BTreeMap<&str, &Module>,
        aliases: &BTreeMap<&str, &str>,
        module: &str,
        path: &[String],
        exported: bool,
        visiting: &mut BTreeSet<(String, Vec<String>)>,
    ) -> Result<Option<(String, u32)>, String> {
        if !visiting.insert((module.to_string(), path.to_vec())) {
            return Err("cyclic monitor target".to_string());
        }
        let Some(ast) = catalog.get(module) else {
            return Ok(None);
        };
        let Some(root) = path.first() else {
            return Err("empty monitor target".to_string());
        };
        let surface = visibility::surface(ast);
        if exported && surface.declared.contains(root) && !surface.public.contains(root) {
            return Err(format!(
                "`{module}.{root}` is private; add `pub` to export it"
            ));
        }
        for decl in &ast.decls {
            let callable = match &decl.kind {
                DeclKind::Def(def) | DeclKind::Provide(def, _) => Some(def.as_ref()),
                DeclKind::Agent(agent) => Some(&agent.callable),
                DeclKind::Circuit(circuit) => Some(&circuit.callable),
                _ => None,
            };
            if let Some(def) = callable {
                if &def.name == root {
                    return if path.len() == 1 {
                        Ok(Some((module.to_string(), def.span.start)))
                    } else {
                        Err("a callable has no monitored member".to_string())
                    };
                }
            }
            let DeclKind::Import {
                module: imported,
                names,
                alias,
                membrane,
                ..
            } = &decl.kind
            else {
                continue;
            };
            if membrane.is_foreign() {
                continue;
            }
            let target = resolve_module(imported, package, catalog, aliases).or_else(|| {
                visibility::stdlib_stem(imported).filter(|stem| catalog.contains_key(*stem))
            });
            match names {
                Some(names) => {
                    if let Some((name, _)) = names
                        .iter()
                        .find(|(name, alias)| alias.as_ref().unwrap_or(name) == root)
                    {
                        let Some(target) = target else {
                            return Ok(None);
                        };
                        let mut member = vec![name.clone()];
                        member.extend_from_slice(&path[1..]);
                        return resolve(package, catalog, aliases, target, &member, true, visiting);
                    }
                }
                None if alias.as_ref().or_else(|| imported.last()) == Some(root) => {
                    if path.len() == 1 {
                        return Err("a module namespace is not a monitored callable".to_string());
                    }
                    let Some(target) = target else {
                        return Ok(None);
                    };
                    return resolve(
                        package,
                        catalog,
                        aliases,
                        target,
                        &path[1..],
                        true,
                        visiting,
                    );
                }
                _ => {}
            }
        }
        Err(format!(
            "`{module}.{}` is missing or is not a supported Sema callable",
            path.join(".")
        ))
    }
    let catalog: BTreeMap<&str, &Module> = modules.iter().copied().collect();
    let aliases = short_aliases(&catalog);
    let mut bindings = Vec::new();
    let mut findings = Vec::new();
    for (module, ast) in modules {
        for decl in &ast.decls {
            let DeclKind::Suite(suite) = &decl.kind else {
                continue;
            };
            if suite.kw != SuiteKind::Monitor {
                continue;
            }
            let Some(path) = &suite.on else { continue };
            let target = resolve(
                package,
                &catalog,
                &aliases,
                module,
                path,
                false,
                &mut BTreeSet::new(),
            );
            match target {
                Ok(Some((target_module, target_span))) => bindings.push((
                    module.to_string(),
                    suite.name.clone(),
                    target_module,
                    target_span,
                )),
                Ok(None) if !full_view => {}
                result => {
                    let reason = result
                        .err()
                        .unwrap_or_else(|| "target module is unavailable".to_string());
                    findings.push((module.to_string(), decl.span,
                        format!("monitor `{}` watches `{}`, which is no function declared or imported here — nothing would ever trigger it: {reason}", suite.name, path.join("."))));
                }
            }
        }
    }
    (bindings, findings)
}

fn imported_names<'a>(
    project_package: &str,
    modules: &'a CheckedModules,
    stdlib: &'a [(&'static str, Module)],
    native_origins: &BTreeSet<String>,
) -> Vec<crate::typecheck::ImportedNames<'a>> {
    let view: Vec<(&str, &Module)> = modules
        .iter()
        .map(|(name, _, _, module)| (name.as_str(), module))
        .collect();
    let stdlib: Vec<(&str, &Module)> = stdlib
        .iter()
        .map(|(name, module)| (*name, module))
        .collect();
    resolved_import_names(project_package, &view, &stdlib, Some(native_origins))
}

pub(crate) fn resolved_import_names<'a>(
    project_package: &str,
    modules: &[(&str, &'a Module)],
    stdlib: &[(&str, &'a Module)],
    // None means this caller supplied only actually admitted embedded providers.
    admitted_embedded: Option<&BTreeSet<String>>,
) -> Vec<crate::typecheck::ImportedNames<'a>> {
    use crate::typecheck::ImportedOrigin;
    let project: BTreeMap<&str, &Module> = modules.iter().copied().collect();
    let aliases = short_aliases(&project);
    let resolve = |path: &[String]| {
        resolve_module(path, project_package, &project, &aliases)
            .map(|name| project[name])
            .or_else(|| {
                let stem = visibility::stdlib_stem(path)
                    .or_else(|| (path.len() == 1).then(|| path[0].as_str()))?;
                stdlib
                    .iter()
                    .find(|(candidate, _)| *candidate == stem)
                    .map(|(_, module)| *module)
            })
    };
    let surfaces: BTreeMap<usize, ModuleSurface> = modules
        .iter()
        .chain(stdlib)
        .map(|(_, module)| {
            // Pointer identity here denotes the admitted provider, never its spelling.
            let surface = if let Some((stem, _)) = stdlib.iter().find(|(stem, ast)| {
                std::ptr::eq(*ast, *module)
                    && admitted_embedded.is_none_or(|names| names.contains(*stem))
            }) {
                visibility::embedded_surface(stem, module)
            } else {
                visibility::surface(module)
            };
            (*module as *const Module as usize, surface)
        })
        .collect();
    let exports = |module: &Module| &surfaces[&(module as *const Module as usize)];
    fn origin<'a, 's>(
        mut provider: &'a Module,
        mut name: String,
        resolve: &impl Fn(&[String]) -> Option<&'a Module>,
        exports: &impl Fn(&Module) -> &'s ModuleSurface,
    ) -> Option<ImportedOrigin<'a>> {
        let mut visited = BTreeSet::new();
        loop {
            if !visited.insert((provider as *const Module as usize, name.clone())) {
                return None;
            }
            let surface = exports(provider);
            if !surface.public.contains(&name) {
                return None;
            }
            if let Some(row) = surface.native.get(&name) {
                return Some(ImportedOrigin::Native(row));
            }
            let forwarded = provider.decls.iter().rev().find_map(|decl| {
                let DeclKind::Import {
                    pub_: true,
                    module,
                    names: Some(names),
                    membrane,
                    ..
                } = &decl.kind
                else {
                    return None;
                };
                if membrane.is_foreign() {
                    return None;
                }
                names
                    .iter()
                    .find(|(original, alias)| alias.as_ref().unwrap_or(original) == &name)
                    .map(|(original, _)| (module, original.clone()))
            });
            let Some((path, original)) = forwarded else {
                return Some(ImportedOrigin::Source(provider, name));
            };
            provider = resolve(path)?;
            name = original;
        }
    }
    modules
        .iter()
        .map(|(_, module)| {
            let mut bound = crate::typecheck::ImportedNames::new();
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
                    continue;
                }
                let Some(provider) = resolve(path) else {
                    continue;
                };
                match names {
                    Some(names) => {
                        for (name, alias) in names {
                            if let Some(value) = origin(provider, name.clone(), &resolve, &exports)
                            {
                                bound.insert(alias.as_ref().unwrap_or(name).clone(), value);
                            }
                        }
                    }
                    None => {
                        if let Some(root) = alias.as_ref().or_else(|| path.last()) {
                            let surface = exports(provider);
                            let mut members = BTreeMap::new();
                            for name in surface.public.iter().cloned() {
                                if let Some(value) =
                                    origin(provider, name.clone(), &resolve, &exports)
                                {
                                    bound.insert(format!("{root}.{name}"), value.clone());
                                    members.insert(name, value);
                                }
                            }
                            if !surface.native.is_empty() {
                                bound.insert(
                                    root.clone(),
                                    ImportedOrigin::Namespace(std::rc::Rc::new(members)),
                                );
                            }
                        }
                    }
                }
            }
            bound
        })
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
    project_package: &str,
    modules: &CheckedModules,
    stdlib: &[(&'static str, Module)],
    native_origins: &BTreeSet<String>,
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
        .map(|(stem, module)| {
            (
                *stem,
                if native_origins.contains(*stem) {
                    visibility::embedded_surface(stem, module)
                } else {
                    visibility::surface(module)
                },
            )
        })
        .collect();
    let short_aliases = short_aliases(&surfaces);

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

/// A module grouped into a subfolder keeps its folder-qualified id but stays
/// importable by its bare stem when that stem is unambiguous (D80).
fn short_aliases<'a, V>(modules: &BTreeMap<&'a str, V>) -> BTreeMap<&'a str, &'a str> {
    let mut candidates = BTreeMap::<&str, Vec<&str>>::new();
    for name in modules.keys().filter(|name| name.contains('.')) {
        if let Some(stem) = name.rsplit('.').next() {
            candidates.entry(stem).or_default().push(name);
        }
    }
    candidates
        .into_iter()
        .filter_map(|(stem, found)| match found.as_slice() {
            [only] if !modules.contains_key(stem) => Some((stem, *only)),
            _ => None,
        })
        .collect()
}

/// Resolve an import path to a module of this project, or `None` when it names
/// something outside it.
fn resolve_module<'a, V>(
    path: &[String],
    project_package: &str,
    surfaces: &BTreeMap<&'a str, V>,
    short_aliases: &BTreeMap<&'a str, &'a str>,
) -> Option<&'a str> {
    let identity = crate::loader::import_key(path, project_package);
    if crate::visibility::stdlib_stem(path).is_none() {
        if let Some(target) = short_aliases.get(identity.as_ref()) {
            return Some(*target);
        }
    }
    surfaces
        .get_key_value(identity.as_ref())
        .map(|(name, _)| *name)
}

/// The module an import path names, paired with the public surface `check`
/// holds it to: a module of this project, or an admitted embedded stdlib module.
///
/// Project modules are tried first, which is exactly §5.46's shadowing rule:
/// `src/json.sema` wins over `std.json`. Catalog entrypoints canonicalize installed
/// aliases first and admit embedded-origin facts separately, so bare and qualified
/// imports share the same provider without synthesizing native APIs for shadows.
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
        .get_key_value(
            visibility::stdlib_stem(path)
                .or_else(|| (path.len() == 1).then(|| path[0].as_str()))?,
        )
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
            DeclKind::Def(def) | DeclKind::Provide(def, _) => scan_fn(def, &live, &mut report),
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
            if matches!(name, Directive::Restart | Directive::Fallback | Directive::Heal)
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
    let values = crate::config::static_values(root)?;
    let Some(value) = values.get("assurance.default") else {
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

/// Effect-row entries that misname built-in capabilities, as judged by the one
/// effect vocabulary (`effects::classify`).
///
/// An unknown operation on a built-in namespace (`fs.raed`) and an operation on
/// a namespace that has none (`random.sample`) are errors: the built-in
/// namespaces are closed, so such an entry is authority nothing will ever
/// check. An unknown namespace one edit from a built-in (`fss.read`) stays a
/// warning — custom namespaces are open by design (§3.6 "Custom capabilities",
/// D71), so a near-miss may be deliberate; distinct custom names pass silently.
fn effect_row_typos(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    for (def, _) in crate::visibility::callables(module) {
        // Only a spelled-out row can carry a typo: an omitted row names nothing
        // and the wildcard names everything, neither by a misspellable path.
        for effect in def.effects.effects() {
            let path = effect.path.join(".");
            match effects::classify(&path) {
                RowVerdict::Accepted => {}
                RowVerdict::UnknownOp { ns, canonical } => {
                    let op = effect.path.get(1).map(String::as_str).unwrap_or("");
                    let hint = crate::resolve::did_you_mean(op, canonical.iter().copied())
                        .map(|best| format!("; did you mean `{ns}.{best}`?"))
                        .unwrap_or_default();
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        effect.span,
                        format!(
                            "effect `{path}` in `{}()` names an unknown operation on the built-in namespace `{ns}` (canonical: {}){hint}",
                            def.name,
                            canonical.join(", ")
                        ),
                    ));
                }
                RowVerdict::AtomicWithOp { ns } => diags.push(Diagnostic::new(
                    file,
                    src,
                    effect.span,
                    format!(
                        "effect `{path}` in `{}()` qualifies the built-in namespace `{ns}`, which authorises no operations; write `!{{{ns}}}`",
                        def.name
                    ),
                )),
                RowVerdict::NamespaceTypo { builtin } => diags.push(Diagnostic::warn(
                    file,
                    src,
                    effect.span,
                    format!(
                        "effect namespace `{}` in `{}()` is one edit away from the built-in `{builtin}` — likely a typo (custom capability names are allowed; pick a distinct name to silence this)",
                        effect.path.first().map(String::as_str).unwrap_or(""),
                        def.name
                    ),
                )),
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
            DeclKind::Def(def) | DeclKind::Provide(def, _) => {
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
            DeclKind::Def(def) | DeclKind::Provide(def, _) => {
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
        DeclKind::Provide(d, _) => d.name.clone(),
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
fn agentic_declarations(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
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
                if def.effects.is_declared() {
                    diags.push(Diagnostic::new(file, src, def.span, format!("agent `{}` effects are derived from its model, tools, and delegation pool; remove the authored effect row", def.name)));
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
                // Spawning is detected from the AST (a `spawn` expression in
                // the body), never from source text — a comment cannot trip it.
                let spawns = crate::budget::body_spawns(&def.body);
                let declares_spawn = def
                    .effects
                    .effects()
                    .iter()
                    .any(|e| e.path.join(".") == "agent.spawn");
                if spawns && !declares_spawn {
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
            }
            _ => {}
        }
    }
}

/// §5.54: at `assure silver`+ an `agent`/`circuit` must cap every budget
/// dimension its derived row can consume — `model_calls` when it can invoke a
/// model, `agent_calls` when it (transitively) invokes agents, `spawn_depth`
/// when it (transitively) spawns — and is never asked for a cap it cannot
/// consume.
fn budget_requirements(
    package: &str,
    modules: &CheckedModules,
    grades: &[Grade],
    effects: &crate::effect_infer::EffectSummary,
    diags: &mut Vec<Diagnostic>,
) {
    let view: Vec<(&str, &Module)> = modules
        .iter()
        .map(|(name, _, _, module)| (name.as_str(), module))
        .collect();
    let consumption = crate::budget::consumption(&view, package);
    for (index, ((module_name, file, src, module), base_grade)) in
        modules.iter().zip(grades).enumerate()
    {
        for decl in &module.decls {
            let (def, kind) = match &decl.kind {
                DeclKind::Agent(agent) => (&agent.callable, "agent"),
                DeclKind::Circuit(circuit) => (&circuit.callable, "circuit"),
                _ => continue,
            };
            let grade = function_grade(def, *base_grade);
            if !grade.requires_explicit_rows() {
                continue;
            }
            let mut consumes = consumption
                .get(&(module_name.clone(), def.name.clone()))
                .copied()
                .unwrap_or_default();
            consumes.spawns |= matches!(
                effects.row(index, def.span),
                Some(crate::effect_infer::InferredRow::Row(row)) if row.contains("agent.spawn")
            );
            let invokes_model = kind == "agent"
                || def
                    .effects
                    .effects()
                    .iter()
                    .any(|e| e.path.join(".") == "model.invoke")
                || matches!(
                    effects.row(index, def.span),
                    Some(crate::effect_infer::InferredRow::Row(row)) if row.contains("model.invoke")
                )
                || consumes.agents;
            let declared: BTreeSet<String> = crate::budget::budget_clauses(&def.body)
                .flat_map(|stmt| match &stmt.kind {
                    StmtKind::Directive { kwargs, .. } => kwargs
                        .iter()
                        .map(|(key, _)| key.clone())
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                })
                .collect();
            for (needed, key, why) in [
                (invokes_model, "model_calls", "it can invoke a model"),
                (consumes.agents, "agent_calls", "it can invoke agents"),
                (consumes.spawns, "spawn_depth", "it can spawn tasks"),
            ] {
                if needed && !declared.contains(key) {
                    diags.push(Diagnostic::new(
                        file,
                        src,
                        def.span,
                        format!(
                            "{kind} `{}` needs `budget {key}=...` at assure {} because {why} (§5.54 Budgets)",
                            def.name,
                            grade.label()
                        ),
                    ));
                }
            }
        }
    }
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

    fn messages(source: &str) -> Vec<String> {
        diagnostics(source)
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.message.clone())
            .collect()
    }

    #[test]
    fn solve_block_clauses_are_read_inside_solve_only() {
        // `var`/`constraint` execute inside `solve:` (tests/solver.rs): no
        // clause error there; outside `solve:` nothing reads them.
        let source = "def pick() -> int !{}:\n    solve:\n        var x in 1..5\n        constraint x > 3\n    return x\n";
        let errors = messages(source);
        assert!(
            !errors.iter().any(|m| m.contains("`solve:` clause")),
            "{errors:?}"
        );
        let stray = "def pick() -> int !{}:\n    constraint 1 > 0\n    return 1\n";
        assert!(
            messages(stray)
                .iter()
                .any(|m| m.contains("`constraint` is a `solve:` clause")),
            "{:?}",
            messages(stray)
        );
    }

    #[test]
    fn inert_supervise_vocabulary_is_an_error() {
        // `lane`/`enter` have no runtime semantics in a supervise body
        // (D128): they are unknown statements, rejected as errors (D152).
        let source = "def robust(x: int) -> int !{}:\n    supervise cycle:\n        restart limit=2\n        lane best_effort\n        enter recovery\n        fallback 0\n        return x\n    return 0\n";
        let errors = messages(source);
        for inert in ["`lane`", "`enter`"] {
            assert!(
                errors
                    .iter()
                    .any(|m| m.contains("unknown statement") && m.contains(inert)),
                "{inert} must be an error: {errors:?}"
            );
        }
    }

    #[test]
    fn inert_directives_inside_test_bodies_are_errors() {
        // A `test` body is executed, so an inert directive there is a silently
        // unverified claim: `verify x == y` would assert nothing. It is an
        // error; `ensure` is the real construct.
        let source =
            "def one() -> int !{}:\n    return 1\n\ntest \"one is one\":\n    verify one() == 1\n";
        let errors = messages(source);
        assert!(
            errors
                .iter()
                .any(|m| m.contains("unknown statement `verify`")),
            "an inert `verify` in a test body must be an error: {errors:?}"
        );
        let fixed =
            "def one() -> int !{}:\n    return 1\n\ntest \"one is one\":\n    ensure one() == 1\n";
        assert!(messages(fixed).is_empty(), "{:?}", messages(fixed));
    }

    #[test]
    fn unenforced_supervise_clauses_are_errors() {
        let source = "def robust(x: int) -> int !{}:\n    supervise cycle:\n        restart limit=2, window=30s\n        rollout shadow -> canary -> full\n        heal attempts=1, window=1h, scope=patch:\n            require true\n            rollout shadow -> full\n        fallback 0\n        return x\n    return 0\n";
        let errors = messages(source);
        // `window=` and `attempts=` are enforced — no error targets them.
        assert!(
            !errors.iter().any(|m| m.starts_with("`restart window=")
                || m.starts_with("`heal window=")
                || m.starts_with("`heal attempts=")),
            "{errors:?}"
        );
        assert!(
            errors
                .iter()
                .any(|m| m.contains("`heal scope=` is not implemented")),
            "{errors:?}"
        );
        // rollout OUTSIDE heal is unread — an error; INSIDE heal it is read.
        assert_eq!(
            errors
                .iter()
                .filter(|m| m.contains("`rollout` stages are read only inside"))
                .count(),
            1,
            "exactly the supervise-level rollout is an error: {errors:?}"
        );
    }

    #[test]
    fn unknown_builtin_ops_are_errors_while_namespace_near_misses_warn() {
        // Near-miss namespace: one edit from a built-in. Custom namespaces are
        // open (D71), so this stays a warning.
        let typo_ns = "def f() -> int !{fss.read}:\n    return 1\n";
        let found = diagnostics(typo_ns);
        let near_miss = found
            .iter()
            .find(|d| d.message.contains("one edit away from the built-in `fs`"))
            .expect("namespace near-miss is reported");
        assert_eq!(near_miss.severity, Severity::Warning);
        // Unknown op on a built-in namespace: the built-in namespaces are
        // closed, so this is authority nothing checks — an error, with a fix.
        let typo_op = "def f() -> int !{fs.raed}:\n    return 1\n";
        let found = diagnostics(typo_op);
        let unknown = found
            .iter()
            .find(|d| {
                d.message
                    .contains("unknown operation on the built-in namespace `fs`")
            })
            .expect("unknown built-in op is reported");
        assert_eq!(unknown.severity, Severity::Error);
        assert!(
            unknown.message.contains("did you mean `fs.read`?"),
            "{}",
            unknown.message
        );
        let atomic = diagnostics("def f() -> int !{random.sample}:\n    return 1\n");
        assert!(atomic.iter().any(
            |d| d.severity == Severity::Error && d.message.contains("authorises no operations")
        ));
        // A genuinely custom capability is a feature — silent.
        let custom = "def q() -> int !{mysql.query}:\n    return 7\n\ndef main() -> None !{mysql.query, observe.record}:\n    print(q())\n";
        let found = diagnostics(custom);
        assert!(
            found.is_empty(),
            "{:?}",
            found.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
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

    fn errors(source: &str) -> Vec<String> {
        diagnostics(source)
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.message)
            .collect()
    }

    fn assert_error(source: &str, needle: &str) {
        let found = errors(source);
        assert!(
            found.iter().any(|m| m.contains(needle)),
            "expected an error containing {needle:?}, got {found:?}"
        );
    }

    fn assert_clean(source: &str) {
        let found = errors(source);
        assert!(found.is_empty(), "expected no errors, got {found:?}");
    }

    #[test]
    fn undefined_names_are_errors_with_a_suggestion() {
        assert_error(
            "def f(count: int) -> int !{}:\n    return cuont + 1\n",
            "undefined name `cuont` — did you mean `count`?",
        );
        assert_error(
            "def f() -> int !{}:\n    return helpr(1)\n\ndef helper(x: int) -> int !{}:\n    return x\n",
            "undefined name `helpr` — did you mean `helper`?",
        );
        assert_error(
            "def f() -> float !{}:\n    return math.sqrt(2.0)\n",
            "module `math` used without import — add `import math`",
        );
        assert_error(
            "def f(xs: list[int]) -> None !{}:\n    append(xs, 1)\n",
            "`append` is a method, not a free function",
        );
    }

    #[test]
    fn every_binding_form_resolves() {
        // Params, locals, `mut`, loop/comprehension/lambda/match/with/except
        // bindings, imports, module declarations, constructors, prelude
        // builtins, native modules after `import`, and nested defs.
        let source = "\
import math
from std.cache import memoize

LIMIT = 3

struct Point:
    x: int

enum Shape:
    circle(r: float)
    square

def total(xs: list[int], scale: int) -> int !{}:
    mut acc = 0
    for x in xs:
        acc = acc + x * scale
    doubled = [y * 2 for y in xs if y < LIMIT]
    inc = lambda v: v + 1
    def nested(z: int) -> int:
        return z + acc
    match Shape.square:
        case Shape.circle(r):
            acc = acc + int(r)
        case _:
            acc = acc + nested(len(doubled))
    expect parsed = Point(x=inc(1)):
        acc = acc + parsed.x
    except Error as err:
        acc = acc + len(err.message)
    return acc + int(math.sqrt(4.0)) + len(str(memoize))
";
        assert_clean(source);
    }

    #[test]
    fn names_bound_inside_a_child_frame_do_not_leak() {
        // A `match` arm runs in a child frame (`Interp` binds into
        // `env.child()`), so a name it binds is gone after the match.
        assert_error(
            "def f(n: int) -> int !{}:\n    match n:\n        case 1:\n            label = 10\n        case _:\n            label = 20\n    return label\n",
            "undefined name `label`",
        );
    }

    #[test]
    fn unknown_types_are_errors_and_known_ones_are_not() {
        assert_error(
            "struct Point:\n    x: int\n\ndef f(p: Pointt) -> int !{}:\n    return 1\n",
            "unknown type `Pointt` — did you mean `Point`?",
        );
        assert_error(
            "def f() -> Frobnicator !{}:\n    return 1\n",
            "unknown type `Frobnicator`",
        );
        assert_clean(
            "trait Shape:\n    def area(self) -> float\n    def same(self, other: Self) -> bool:\n        return true\n\n\
def first[T](xs: list[T]) -> Option[T] !{}:\n    return None\n\n\
def parse(raw: str) -> Result[int, ValueError] !{}:\n    return Ok(1)\n",
        );
    }

    #[test]
    fn attribute_typos_on_known_receivers_are_errors() {
        let source = "struct Point:\n    x: int\n    y: int\n\n    def norm(self) -> int:\n        return self.x + self.y\n\n\
def f(p: Point) -> int !{}:\n    return p.z + p.norm()\n";
        assert_error(source, "struct `Point` has no field or method `z`");
        assert_error(
            "struct Point:\n    x: int\n\ndef f(p: Point) -> int !{}:\n    return p.xx\n",
            "did you mean `x`?",
        );
        // Unknown/erased receivers and type-level access are left alone.
        assert_clean(
            "enum Color:\n    red\n    blue\n\ndef f(p: any, q) -> Color !{}:\n    w = p.anything + q.whatever\n    return Color.red\n",
        );
    }

    #[test]
    fn immutable_rebinding_is_an_error_with_a_mut_fix() {
        assert_error(
            "def f() -> int !{}:\n    i = 0\n    i = i + 1\n    return i\n",
            "cannot rebind `i`: it was bound immutably on line 2",
        );
        assert_error(
            "def f() -> int !{}:\n    i = 0\n    i = i + 1\n    return i\n",
            "declare it `mut i = ...` there",
        );
        // Alternating branches inside a loop rebind across iterations.
        assert_error(
            "def f(n: int) -> int !{}:\n    for k in range(n):\n        if k > 1:\n            label = 1\n        else:\n            label = 2\n    return n\n",
            "cannot rebind `label`",
        );
        // A module-level constant cannot be rebound from a function.
        assert_error(
            "LIMIT = 3\n\ndef f() -> int !{}:\n    LIMIT = 4\n    return LIMIT\n",
            "cannot rebind `LIMIT`",
        );
        // What the runtime allows stays clean: `mut`, parameters, loop
        // variables, a loop body re-running one statement, branches that
        // each bind once, and a returning branch.
        assert_clean(
            "def f(n: int, xs: list[int]) -> int !{}:\n    mut total = 0\n    n = n + 1\n    for x in xs:\n        row = x * 2\n        total = total + row\n    if n > 3:\n        kind = 1\n    else:\n        kind = 2\n    if n > 10:\n        early = 1\n        return early\n    early = 2\n    return total + kind + early\n",
        );
    }

    #[test]
    fn augmented_assignment_requires_a_mut_binding() {
        assert_error(
            "def f() -> int !{}:\n    x = 1\n    x += 1\n    return x\n",
            "cannot rebind `x`",
        );
        assert_clean(
            "def f(xs: list[int]) -> int !{}:\n    mut x = 1\n    x += 2\n    x *= 3\n    x //= 2\n    x %= 7\n    x -= 1\n    xs[0] += 1\n    return x\n",
        );
    }

    #[test]
    fn print_in_an_explicitly_pure_body_is_an_error_but_inferred_rows_stay_open() {
        assert_error(
            "def f() -> int !{}:\n    print(\"hi\")\n    return 1\n",
            "call to `print` requires undeclared effect(s) `observe.record`",
        );
        assert_clean("def f() -> int !{observe.record}:\n    print(\"hi\")\n    return 1\n");
        // An omitted row is inferred; the demand surfaces at a pure caller.
        let inferred = "def helper() -> int:\n    print(\"hi\")\n    return 1\n\ndef main() -> None !{}:\n    x = helper()\n";
        let found = errors(inferred);
        assert!(
            found
                .iter()
                .any(|m| m
                    .contains("call to `helper` requires undeclared effect(s) `observe.record`")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|m| m.contains("call to `print`")),
            "{found:?}"
        );
    }

    #[test]
    fn assert_is_a_hard_error() {
        assert_error(
            "def f() -> int !{}:\n    assert 1 == 1\n    return 1\n",
            sema_core::parser::ASSERT_REJECTED,
        );
    }

    #[test]
    fn a_single_file_runs_the_whole_pipeline() {
        // The type checker and the effect-containment check used to be
        // project-only; a file now gets exactly the same passes.
        assert_error("def f() -> int !{}:\n    return \"text\"\n", "return");
        assert_error(
            "def g() -> int !{fs.read}:\n    return 1\n\ndef f() -> int !{}:\n    return g()\n",
            "requires undeclared effect(s) `fs.read`",
        );
    }
}
