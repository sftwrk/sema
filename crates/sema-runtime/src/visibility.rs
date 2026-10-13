//! Module visibility and the import graph (LANGUAGE §5.18).
//!
//! Declarations are **module-private by default**; `pub` marks the public
//! surface, and re-export is explicit (`pub from a.b import N`). This module is
//! the single source of truth for "which names does module M export" and for
//! the shape of the import graph, so the static checker (`check.rs`) and the
//! loader's import resolution (`loader.rs`) apply one rule and report it with
//! one wording.
//!
//! Every declaration kind that binds an importable top-level name carries a
//! `pub_` flag, so no kind is exempt from the rule. The two kinds that bind no
//! importable name are `operator`, which dispatches on its symbol, and
//! `theorem`, which is a static proof obligation with no runtime value
//! (`register_module` declares nothing for it). Neither can be the target of an
//! import, so neither has a public surface — and the parser rejects `pub` on
//! them rather than accepting a marker that would mean nothing.
//!
//! One rule the spec leaves to the implementation, decided and documented here:
//! **members follow their container.** Enum variants, struct fields, `impl`
//! methods, trait members, and policy-embedded helper functions carry no
//! visibility marker of their own — §5.18 defines per-*declaration* granularity
//! and explicitly rejects finer scoping ("file-scope `pub` granularity" and
//! implicit re-export are both listed as rejected alternatives). A `pub enum`
//! therefore exports its variants, a `pub struct` its fields, and a method is
//! reachable exactly when the type or trait it is attached to is.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::{AssignTarget, DeclKind, FnDef, Module, Stmt, StmtKind, SuiteKind, TypeKind};
use sema_core::span::Span;

/// Module id -> the module ids it imports. Membrane imports (`native`/`ported`)
/// are excluded by the builders: they leave the Sema package graph.
pub(crate) type ImportGraph = BTreeMap<String, BTreeSet<String>>;

/// The top-level names a module declares, split by visibility.
///
/// Both halves are retained because the two failure modes must stay
/// distinguishable: a name absent from `declared` is a typo, while a name in
/// `declared` but missing from `public` is a visibility mistake. §5.18 requires
/// the latter to be "a compile error naming the missing `pub`".
#[derive(Debug, Default)]
pub(crate) struct ModuleSurface {
    /// Every top-level name, public or private.
    pub declared: BTreeSet<String>,
    /// The subset other modules may import.
    pub public: BTreeSet<String>,
    /// Module-level name bindings (`NAME = expr`, `pub NAME = expr`): their
    /// values exist only once the module's top level has run, so importers
    /// bind them after it (loader pass 3).
    pub bindings: BTreeSet<String>,
    /// Top-level names both declared (a `def`, type, import, …) and bound by
    /// a module-level assignment: the assignment would silently replace the
    /// declaration at load, so `sema check` and the loader both reject it.
    pub collisions: Vec<NameCollision>,
    /// Only undeclared, concrete Runtime functions from an actually embedded provider.
    pub native: BTreeMap<String, &'static crate::native_registry::NativeSignature>,
}

/// A top-level name a declaration and a module-level assignment both bind.
#[derive(Debug)]
pub(crate) struct NameCollision {
    pub name: String,
    /// The declaration (or import) of the name.
    pub declaration: Span,
    /// The module-level assignment.
    pub binding: Span,
}

impl NameCollision {
    /// The one wording, given the declaration's line.
    pub fn message(&self, declaration_line: u32) -> String {
        format!(
            "`{}` is already declared on line {declaration_line}; a module-level binding cannot reuse a declared name — rename one of them",
            self.name
        )
    }

    /// The load-time wording (the loader has no source lines).
    pub fn load_error(&self, module: &str) -> String {
        format!(
            "DefinitionError: module `{module}`: `{}` is both declared and bound by a module-level assignment; a module-level binding cannot reuse a declared name — rename one of them",
            self.name
        )
    }
}

impl ModuleSurface {
    fn add(&mut self, name: &str, exported: bool) {
        if exported {
            self.public.insert(name.to_string());
        }
        self.declared.insert(name.to_string());
    }

    /// The name exists in this module but is not part of its public surface.
    pub fn is_private(&self, name: &str) -> bool {
        !self.public.contains(name) && self.declared.contains(name)
    }
}

/// The embedded-stdlib module an import path explicitly names.
///
/// The `std` package ships inside the runtime rather than on disk (§5.46), so
/// `std.<stem>` resolves by its last segment — the id the loader registers the
/// embedded module under. Shared by `loader::import_source` and `check`'s
/// import resolution so one rule decides what `std.…` means and both surfaces
/// hold a stdlib import to the same public surface.
pub(crate) fn stdlib_stem(path: &[String]) -> Option<&str> {
    match path.split_first() {
        Some((head, _)) if head == "std" => path.last().map(String::as_str),
        _ => None,
    }
}

/// Split a module's top-level names into declared and public sets.
///
/// `pub` on an `import` is a re-export: the *local* binding (the alias when
/// present, otherwise the imported name) joins this module's public surface,
/// which is what makes `pub from finops.domain import Money` re-export `Money`.
pub(crate) fn surface(module: &Module) -> ModuleSurface {
    let mut out = ModuleSurface::default();
    // Where each name is first declared / first bound, for collisions.
    let mut declared_at: BTreeMap<String, Span> = BTreeMap::new();
    let mut bound_at: BTreeMap<String, Span> = BTreeMap::new();
    for decl in &module.decls {
        // This declaration's names collect alone, then join the rest.
        let earlier = std::mem::take(&mut out.declared);
        let mut is_binding = false;
        match &decl.kind {
            DeclKind::Import {
                pub_,
                names,
                alias,
                module: path,
                ..
            } => match names {
                // `[pub] from a.b import N [as M]` binds one name per entry.
                Some(names) => {
                    for (name, alias) in names {
                        out.add(alias.as_ref().unwrap_or(name), *pub_);
                    }
                }
                // `[pub] import a.b [as x]` binds the namespace handle itself.
                None => {
                    if let Some(bind) = alias.as_ref().or_else(|| path.last()) {
                        out.add(bind, *pub_);
                    }
                }
            },
            DeclKind::Def(def) | DeclKind::Provide(def, _) => out.add(&def.name, def.pub_),
            DeclKind::Agent(agent) => out.add(&agent.callable.name, agent.callable.pub_),
            DeclKind::Circuit(circuit) => out.add(&circuit.callable.name, circuit.callable.pub_),
            DeclKind::Struct(decl) => out.add(&decl.name, decl.pub_),
            DeclKind::Enum(decl) => out.add(&decl.name, decl.pub_),
            DeclKind::Trait(decl) => out.add(&decl.name, decl.pub_),
            DeclKind::Model { pub_, name, .. } => out.add(name, *pub_),
            DeclKind::Bridge(bridge) => out.add(&bridge.name, bridge.pub_),
            DeclKind::Equation(equation) => out.add(&equation.name, equation.pub_),
            DeclKind::Suite(suite) => {
                out.add(&suite.name, suite.pub_);
                // Policy-embedded helpers (e.g. `redact_phi`) are members of the
                // policy, so they follow its visibility.
                if suite.kw == SuiteKind::Policy {
                    for stmt in &suite.body {
                        if let StmtKind::Def(def) = &stmt.kind {
                            out.add(&def.name, suite.pub_);
                        }
                    }
                }
            }
            DeclKind::Stmt(Stmt {
                kind:
                    StmtKind::Assign {
                        target: AssignTarget::Name(name),
                        ..
                    },
                span,
            }) => {
                out.add(name, decl.pub_binding);
                out.bindings.insert(name.clone());
                bound_at.entry(name.clone()).or_insert(*span);
                is_binding = true;
            }
            // `operator` and `theorem` bind no importable name (see the module
            // docs), and `impl` blocks, `assure`, `policy attach`, `test`, and
            // bare statements declare no top-level name at all.
            _ => {}
        }
        let added = std::mem::replace(&mut out.declared, earlier);
        for name in added {
            if !is_binding {
                declared_at.entry(name.clone()).or_insert(decl.span);
            }
            out.declared.insert(name);
        }
    }
    out.collisions = bound_at
        .into_iter()
        .filter_map(|(name, binding)| {
            let declaration = *declared_at.get(&name)?;
            Some(NameCollision {
                name,
                declaration,
                binding,
            })
        })
        .collect();
    out
}

/// Combine an admitted embedded module with its implemented native exports.
/// Callers must establish embedded origin; a matching module name is not evidence.
pub(crate) fn embedded_surface(stem: &str, module: &Module) -> ModuleSurface {
    let mut exports = surface(module);
    for row in crate::native_registry::runtime_namespace_functions(stem) {
        if !exports.declared.contains(row.name) {
            exports.native.insert(row.name.to_string(), row);
            exports.add(row.name, true);
        }
    }
    exports
}

/// One callable and whether it is reachable from outside the module.
pub(crate) type Callable<'a> = (&'a FnDef, bool);

/// Every callable a module declares, paired with its visibility.
///
/// Members follow their container (see the module docs): a method of a `pub`
/// type is public, a `def` nested inside a body never is. `provide` binds a
/// provider, not a callable with an effect row (§5.15), so only the defs inside
/// its body are collected.
///
/// Shared by `crate::check` and `crate::assure` so the `sema check` diagnostic
/// and the `sema assure --grade` gate see one set of callables with one notion
/// of public.
pub(crate) fn callables(module: &Module) -> Vec<Callable<'_>> {
    let surface = surface(module);
    let mut out = Vec::new();
    for decl in &module.decls {
        let exported = |name: &String| surface.public.contains(name);
        match &decl.kind {
            DeclKind::Def(def) => {
                out.push((&**def, exported(&def.name)));
                nested_callables(&def.body, &mut out);
            }
            DeclKind::Provide(def, _) => nested_callables(&def.body, &mut out),
            DeclKind::Agent(agent) => {
                out.push((&agent.callable, exported(&agent.callable.name)));
                nested_callables(&agent.callable.body, &mut out);
            }
            DeclKind::Circuit(circuit) => {
                out.push((&circuit.callable, exported(&circuit.callable.name)));
                nested_callables(&circuit.callable.body, &mut out);
            }
            DeclKind::Struct(decl) => members(&decl.items, exported(&decl.name), &mut out),
            DeclKind::Enum(decl) => members(&decl.items, exported(&decl.name), &mut out),
            DeclKind::Trait(decl) | DeclKind::Suite(decl) => {
                members(&decl.body, exported(&decl.name), &mut out)
            }
            DeclKind::Bridge(bridge) => members(&bridge.items, exported(&bridge.name), &mut out),
            DeclKind::Impl(implementation) => {
                let public = match &implementation.for_type.kind {
                    TypeKind::Named { path, .. } => path.last().is_some_and(exported),
                    _ => false,
                };
                members(&implementation.items, public, &mut out)
            }
            // An `operator` binds no importable name, and `test` bodies are not
            // a surface at all, so their defs are private.
            DeclKind::Operator(operator) => nested_callables(&operator.body, &mut out),
            DeclKind::Test { body, .. } => nested_callables(body, &mut out),
            DeclKind::Stmt(statement) => {
                nested_callables(std::slice::from_ref(statement), &mut out)
            }
            _ => {}
        }
    }
    out
}

/// A container's direct members inherit its visibility; anything deeper — a
/// `def` inside a member's body, or inside a `bridge`'s `expose:` block — is a
/// local definition and private.
fn members<'a>(block: &'a [Stmt], public: bool, out: &mut Vec<Callable<'a>>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => {
                out.push((def, public));
                nested_callables(&def.body, out);
            }
            _ => nested_callables(std::slice::from_ref(statement), out),
        }
    }
}

fn nested_callables<'a>(block: &'a [Stmt], out: &mut Vec<Callable<'a>>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => {
                out.push((def, false));
                nested_callables(&def.body, out);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    nested_callables(body, out);
                }
                if let Some(body) = else_ {
                    nested_callables(body, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::Directive {
                body: Some(body), ..
            } => nested_callables(body, out),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    nested_callables(&arm.body, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                nested_callables(body, out);
                for arm in excepts {
                    nested_callables(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Depth-first search for an import cycle, returning it as a closed path
/// (`a -> b -> a`) so the diagnostic can name the whole loop. §5.18: "cyclic
/// imports are compile errors" reported "with the package graph path".
pub(crate) fn find_import_cycle(edges: &ImportGraph) -> Option<Vec<String>> {
    // `settled` holds nodes proven cycle-free; `path` is the active DFS stack,
    // so an edge back onto it closes a cycle.
    let mut settled = BTreeSet::new();
    let mut path = Vec::new();
    edges
        .keys()
        .find_map(|start| walk(start, edges, &mut settled, &mut path))
}

fn walk(
    node: &str,
    edges: &ImportGraph,
    settled: &mut BTreeSet<String>,
    path: &mut Vec<String>,
) -> Option<Vec<String>> {
    if let Some(at) = path.iter().position(|seen| seen == node) {
        let mut cycle = path[at..].to_vec();
        cycle.push(node.to_string());
        return Some(cycle);
    }
    if settled.contains(node) {
        return None;
    }
    path.push(node.to_string());
    let found = edges.get(node).and_then(|targets| {
        targets
            .iter()
            .find_map(|target| walk(target, edges, settled, path))
    });
    path.pop();
    if found.is_none() {
        settled.insert(node.to_string());
    }
    found
}

/// Order `nodes` so every module follows the ones it imports (Kahn's algorithm,
/// name-ordered for determinism). Resolving imports in this order lets a
/// re-export chain of any depth bind in a single pass.
///
/// Edges leaving `nodes` are ignored, and any node still blocked at the end —
/// only possible inside a cycle, which callers reject separately — is appended
/// in name order, so the result is always a permutation of `nodes`.
pub(crate) fn import_order(nodes: &[String], edges: &ImportGraph) -> Vec<String> {
    let known: BTreeSet<&String> = nodes.iter().collect();
    let mut blockers: BTreeMap<&String, BTreeSet<&String>> = nodes
        .iter()
        .map(|node| {
            let deps = edges
                .get(node)
                .into_iter()
                .flatten()
                .filter(|dep| *dep != node && known.contains(dep))
                .collect();
            (node, deps)
        })
        .collect();
    let mut ordered = Vec::with_capacity(nodes.len());
    while !blockers.is_empty() {
        let Some(ready) = blockers
            .iter()
            .find(|(_, deps)| deps.is_empty())
            .map(|(node, _)| (*node).clone())
        else {
            // Every survivor sits on a cycle; emit them in name order.
            ordered.extend(blockers.into_keys().cloned());
            return ordered;
        };
        blockers.remove(&ready);
        for deps in blockers.values_mut() {
            deps.remove(&ready);
        }
        ordered.push(ready);
    }
    ordered
}

/// `name` exists in `defining` but is not `pub` there. Shared by the static
/// checker and the loader so the fix-it reads the same from either surface.
pub(crate) fn private_import_error(name: &str, defining: &str) -> String {
    format!(
        "`{name}` exists in module `{defining}` but is module-private; mark it `pub` in `{defining}` to export it"
    )
}

/// The same violation reached through a namespace handle (`import a.b as x`
/// then `x.N`).
pub(crate) fn private_member_error(namespace: &str, name: &str, defining: &str) -> String {
    format!(
        "`{namespace}.{name}` exists in module `{defining}` but is module-private; mark `{name}` `pub` in `{defining}` to export it"
    )
}

/// Render a closed cycle path from [`find_import_cycle`].
pub(crate) fn import_cycle_error(cycle: &[String]) -> String {
    format!("cyclic import: {}", cycle.join(" -> "))
}
