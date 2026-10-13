//! Whole-project conservative static checking over the shared typed-IR vocabulary
//! (`sema_core::typed_ir`; LANGUAGE §3.1).
//!
//! The pass builds one registry for functions, structs, enums, traits, native
//! signatures, and equation declarations, then performs flow-sensitive local
//! inference across assignments, branches, loops, destructuring, and match arms.
//! It checks generic substitutions, collection/tuple/function/union/option/result
//! flows, trait bounds, call and return types, effect-row containment, exhaustive
//! finite matches, and the statically knowable equation/tensor/native domains.
//!
//! Analysis remains deliberately sound and conservative: `Any` means the checker
//! could not establish a narrower type, never that runtime coercion is permitted.
//! Generative or foreign values therefore stay unknown until a declared boundary
//! supplies evidence, while every certain mismatch is rejected before execution.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::*;
use sema_core::math_ast::{
    BigOpKind, EqItem, EqItemKind, EquationDef, MathBin, MathExpr, MathKind, MathUnary, OptKind,
};
use sema_core::typed_ir::StaticType as Base;
use sema_core::units;

use crate::effect_infer::EffectSummary;

#[derive(Clone)]
struct FnSig {
    params: Vec<(String, Base, bool, ParamKind)>, // (name, type, has_default, kind)
    ret: Base,
    effects: Option<std::collections::BTreeSet<String>>,
    /// `ported def ... from "..."` — the body is foreign, so an omitted row is
    /// a boundary nothing can infer through, not an inferrable Sema body.
    foreign: bool,
}

struct OperatorSig {
    op: String,
    left: Base,
    right: Base,
    ret: Base,
    effects: Option<BTreeSet<String>>,
}

struct StructField {
    name: String,
    ty: Base,
    has_default: bool,
}

#[derive(Clone, Default)]
struct TypeEnv {
    locals: BTreeMap<String, Base>,
    native_values: BTreeMap<String, NativeValue>,
    bound_methods: BTreeMap<String, (String, String)>,
    /// A merged method value retains its proven return/effect type, but its
    /// lowered function type does not prove keyword names or required arity.
    erased_bound_methods: BTreeSet<String>,
    method_receiver: Option<Base>,
    allowed_effects: Option<std::collections::BTreeSet<String>>,
    local_services: BTreeSet<String>,
    ignored_effect_callee: Option<String>,
    /// Installed only while effect inference walks the bodies; see [`Recorder`].
    recorder: Option<Recorder>,
}

/// Defining source identity, resolved against the registry at the point of use.
/// Never snapshot signatures before return/effect inference has converged.
#[derive(PartialEq, Eq)]
struct SourceCallable {
    module: usize,
    name: String,
}
impl SourceCallable {
    fn signature<'r>(&self, reg: &'r Registry) -> Option<&'r FnSig> {
        reg.module_fns.get(&self.module)?.get(&self.name)
    }
}

#[derive(Clone)]
enum NativeValue {
    Namespace(crate::native_registry::NativeModule),
    Callable(
        &'static crate::native_registry::NativeSignature,
        Option<std::rc::Rc<Base>>,
    ),
    /// Closed embedded export surface; source wrappers retain their own contracts.
    Embedded(std::rc::Rc<BTreeMap<String, Option<NativeValue>>>),
    Source(std::rc::Rc<SourceCallable>),
}

impl NativeValue {
    fn source_type(&self, reg: &Registry) -> Option<Base> {
        let Self::Source(source) = self else {
            return None;
        };
        let signature = source.signature(reg)?;
        Some(Base::Function {
            params: signature
                .params
                .iter()
                .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
                .map(|(_, ty, _, _)| ty.clone())
                .collect(),
            ret: Box::new(signature.ret.clone()),
            effects: signature.effects.clone()?,
        })
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Namespace(a), Self::Namespace(b)) => a == b,
            (Self::Embedded(a), Self::Embedded(b)) => std::rc::Rc::ptr_eq(a, b),
            (Self::Source(a), Self::Source(b)) => a == b,
            (Self::Callable(a, receiver), Self::Callable(b, other_receiver)) => {
                std::ptr::eq(*a, *b) && receiver == other_receiver
            }
            _ => false,
        }
    }
}

/// Effect inference reuses this checker's own callee resolution instead of
/// re-deriving it: [`infer_effects`] walks every body with a recorder
/// installed, and each demand [`check_required_effects`] would police is
/// written to the shared sink rather than enforced. The inferred row and the
/// enforced row therefore come from one resolution and cannot drift.
#[derive(Clone)]
struct Recorder {
    /// `FnDef::span.start` -> graph node for every callable of the module being
    /// walked. Spans are per-module byte offsets, so this is rebuilt per module.
    nodes: std::rc::Rc<BTreeMap<u32, usize>>,
    module: usize,
    /// The node whose body is being walked right now. A nested `def` is its own
    /// node: its calls are demand of the nested body, not of the function that
    /// merely defines it. `None` at module top level, which is not a callable
    /// and has no row — the runtime gate has no frame row there either.
    node: Option<usize>,
    sink: std::rc::Rc<std::cell::RefCell<Vec<Recorded>>>,
}

/// One recorded demand, including defining source identity for stored aliases.
type Recorded = (
    usize,
    usize,
    String,
    crate::effect_demand::EffectDemand,
    sema_core::span::Span,
    Option<std::rc::Rc<SourceCallable>>,
);

impl TypeEnv {
    fn get(&self, name: &str) -> Base {
        self.locals.get(name).cloned().unwrap_or(Base::Any)
    }

    fn set(&mut self, name: impl Into<String>, ty: Base) {
        let name = name.into();
        self.native_values.remove(&name);
        self.bound_methods.remove(&name);
        self.erased_bound_methods.remove(&name);
        self.locals.insert(name, ty);
    }
}

/// The canonical string spelling of a declared row entry. Rendering lives with
/// the demand API so the checker's rows, the runtime's rows, and inference all
/// agree on one spelling.
fn canonical_effect(effect: &Effect) -> String {
    crate::effect_demand::EffectInstance::from_ast(effect)
        .canonical()
        .to_string()
}

/// One interpretation of a declared row as the checker's canonical string set.
/// `None` is the omitted (inferred) row, which is not purity — see
/// `crate::effect_demand`. `!{*}` names no entries, so it becomes the single
/// `*` every containment check here already understands.
fn canonical_row(row: &EffectRow) -> Option<BTreeSet<String>> {
    match row {
        EffectRow::Inferred => None,
        EffectRow::Wildcard(_) => Some(BTreeSet::from(["*".to_string()])),
        EffectRow::Declared(effects) => Some(effects.iter().map(canonical_effect).collect()),
    }
}

fn check_required_effects(
    span: sema_core::span::Span,
    callee: &str,
    demand: &crate::effect_demand::EffectDemand,
    env: &TypeEnv,
    findings: &mut Vec<Finding>,
) {
    check_required_effects_from(span, callee, demand, None, env, findings);
}

fn check_required_effects_from(
    span: sema_core::span::Span,
    callee: &str,
    demand: &crate::effect_demand::EffectDemand,
    source: Option<std::rc::Rc<SourceCallable>>,
    env: &TypeEnv,
    findings: &mut Vec<Finding>,
) {
    if env.ignored_effect_callee.as_deref() == Some(callee) {
        return;
    }
    // Inference mode: capture what would be enforced instead of enforcing it.
    // The declared row is deliberately not consulted here — inference needs the
    // body's demand even for a callable that declared one, so that
    // `declared ⊇ inferred` can be checked at all.
    if let Some(recorder) = &env.recorder {
        if let Some(node) = recorder.node {
            recorder.sink.borrow_mut().push((
                node,
                recorder.module,
                callee.to_string(),
                demand.clone(),
                span,
                source,
            ));
        }
        return;
    }
    let Some(allowed) = &env.allowed_effects else {
        return;
    };
    if allowed.contains("*") {
        return;
    }
    // An undetermined demand enforces nothing here: the checker cannot name a
    // missing effect it cannot see. That silence is NOT purity — see
    // `crate::effect_demand`.
    let missing = demand
        .enforceable()
        .iter()
        .map(|effect| effect.canonical().to_string())
        .filter(|effect| effect == "*" || !effect_row_contains(allowed, effect))
        .collect::<std::collections::BTreeSet<_>>();
    if !missing.is_empty() {
        findings.push((
            span,
            format!(
                "call to `{callee}` requires undeclared effect(s) {}; add them to this function's effect row",
                missing
                    .iter()
                    .map(|effect| format!("`{effect}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
}

fn effect_row_contains(allowed: &std::collections::BTreeSet<String>, required: &str) -> bool {
    let required_path = required.split_once('(').map_or(required, |(path, _)| path);
    allowed.iter().any(|declared| {
        if declared == required || declared == required_path {
            return true;
        }
        if let (Some((declared_path, declared_scope)), Some((required_path, required_scope))) = (
            crate::effect_demand::single_effect_scope(declared),
            crate::effect_demand::single_effect_scope(required),
        ) {
            return declared_path == required_path
                && crate::calls::scope_matches(required_path, declared_scope, required_scope);
        }
        if declared.contains('(') {
            return false;
        }
        required_path
            .strip_prefix(declared)
            .is_some_and(|suffix| suffix.starts_with('.'))
    })
}

/// Everything the checker knows about the program's declared types.
struct Registry {
    /// Shared synthetic service-call signatures; ordinary callables are scoped.
    fns: BTreeMap<String, FnSig>,
    module_fns: BTreeMap<usize, BTreeMap<String, FnSig>>,
    function_module: std::cell::Cell<usize>,
    operators: Vec<OperatorSig>,
    structs: BTreeMap<String, Vec<StructField>>,
    /// Suite field shapes do not make suites ordinary struct constructors.
    suite_fields: BTreeMap<String, Vec<StructField>>,
    suites: BTreeMap<String, SuiteKind>,
    services: BTreeMap<String, BTreeMap<String, FnSig>>,
    service_infos: BTreeMap<String, crate::service::ServiceInfo>,
    container_local_services: BTreeMap<String, BTreeSet<String>>,
    service_impl_effects: BTreeMap<String, BTreeMap<String, Option<BTreeSet<String>>>>,
    wire_catalog: crate::service::WireCatalog,
    enums: BTreeMap<String, std::collections::BTreeSet<String>>,
    types: std::collections::BTreeSet<String>,
    traits: std::collections::BTreeSet<String>,
    supertraits: BTreeMap<String, Vec<String>>,
    conformances: BTreeMap<String, Vec<String>>,
    /// Whether `math.<member>` native-signature checking applies at the point
    enum_payloads: BTreeMap<(String, String), Vec<(String, Base, bool, ParamKind)>>,
    /// currently being walked. Set per module by `check` (the module must
    /// import `math` unaliased and keep the name unbound at top level);
    /// suppressed per function body that locally rebinds `math`.
    native_math: std::cell::Cell<bool>,
    /// Same registry-backed checking for an explicitly imported, unshadowed
    /// `lean` adapter namespace.
    native_lean: std::cell::Cell<bool>,
    /// Same registry-backed checking for the governed `smt` adapter namespace.
    native_smt: std::cell::Cell<bool>,
    /// Same registry-backed checking for the bounded external `cas` namespace.
    native_cas: std::cell::Cell<bool>,
    /// Same registry-backed checking for an explicitly imported, unshadowed
    /// `latex` renderer namespace.
    native_latex: std::cell::Cell<bool>,
    /// Same registry-backed checking for the governed `python` bridge namespace.
    native_python: std::cell::Cell<bool>,
    /// Declared return type of `(trait, method)`, resolved through supertraits.
    /// An `impl` method that omits `-> T` inherits the trait's: the trait, not
    /// the impl, is the authority on the contract (§3.9).
    trait_returns: BTreeMap<(String, String), Base>,
    /// Return sites recorded while return-type inference drives a body walk;
    /// `None` during the ordinary pass, which is therefore unchanged. Interior
    /// mutability keeps the registry shared by `&` everywhere else, exactly as
    /// the `native_*` flags above do.
    return_sites: std::cell::RefCell<Option<Vec<ReturnSite>>>,
    /// `type -> method -> signature`, from `impl`/`trait`/`struct`/`enum`
    /// bodies. A method call resolves here so its demand is real instead of
    /// invisible; an unresolvable receiver stays undetermined, never pure.
    methods: BTreeMap<String, BTreeMap<String, FnSig>>,
    /// Local name -> builtin namespace for the module being walked (`fs`,
    /// `io`, an `import std.io as f` alias). Rebuilt per module alongside the
    /// `native_*` flags, because imports and shadowing are per module.
    namespaces: std::cell::RefCell<BTreeMap<String, String>>,
    /// Inferred rows of the module being walked, keyed by `FnDef::span.start`.
    /// Spans are per-module byte offsets, which is why this is swapped per
    /// module rather than held whole-project. Empty during inference itself.
    inferred_rows: std::cell::RefCell<BTreeMap<u32, BTreeSet<String>>>,
    /// Dimension-carrying callables the module being walked imports by name
    /// from a module outside `fns` (see [`ImportedTypes`]). Swapped per module
    /// like `namespaces`, because imports are per module.
    imported_fns: std::cell::RefCell<BTreeMap<String, FnSig>>,
}

impl Registry {
    fn function(&self, name: &str) -> Option<&FnSig> {
        self.module_fns
            .get(&self.function_module.get())
            .and_then(|functions| functions.get(name))
            .or_else(|| self.fns.get(name))
    }

    fn function_mut(&mut self, name: &str) -> Option<&mut FnSig> {
        let shared = &mut self.fns;
        self.module_fns
            .get_mut(&self.function_module.get())
            .and_then(|functions| functions.get_mut(name))
            .or_else(|| shared.get_mut(name))
    }

    fn register_function_scope(&mut self, module: &Module) {
        let types = &self.types;
        let traits = &self.traits;
        self.module_fns
            .entry(module_identity(module))
            .or_insert_with(|| {
                module
                    .decls
                    .iter()
                    .filter_map(declared_callable)
                    .map(|function| (function.name.clone(), fn_signature(function, types, traits)))
                    .collect()
            });
    }

    /// Whether concrete type `ty` conforms to trait `tr`, following the declared
    /// conformance set and supertrait chains (mirrors the runtime, §3.9).
    fn conforms(&self, ty: &str, tr: &str) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut queue: Vec<String> = self.conformances.get(ty).cloned().unwrap_or_default();
        while let Some(t) = queue.pop() {
            if t == tr {
                return true;
            }
            if seen.contains(&t) {
                continue;
            }
            seen.push(t.clone());
            if let Some(sups) = self.supertraits.get(&t) {
                queue.extend(sups.iter().cloned());
            }
        }
        false
    }
}

/// A found problem: (span, message).
pub type Finding = (sema_core::span::Span, String);

/// One place a body leaves the function: where to report, and what it yields —
/// `None` for a bare `return`, which is a fact about the source and not about
/// how well the other paths could be typed.
type ReturnSite = (sema_core::span::Span, Option<Base>);

/// Type-check every module against a shared (whole-project) registry. Returns
/// findings **per module** (same order as `modules`) so the caller attributes
/// each to the right file — module spans are per-module (start at 0), so they
/// must not be matched across modules.
pub fn check(modules: &[&Module]) -> Vec<Vec<Finding>> {
    check_and_infer(modules, &[]).0
}

/// [`check`], plus the effect rows inference derived for every callable, so
/// governance (`crate::check`) can tell a provably pure module-private helper
/// from one whose row it could not determine. `imports[i]` is what module
/// `i` imports by name (missing entries import nothing typed).
pub fn check_and_infer(
    modules: &[&Module],
    imports: &[ImportedNames],
) -> (Vec<Vec<Finding>>, EffectSummary) {
    let Inference {
        mut reg,
        mut per_module,
        imported,
        effects,
    } = infer(modules, imports);
    // Installing the inferred rows is what turns an omitted row from
    // "unchecked" into "checked against the row it actually needs", at every
    // call site and at every caller.
    install_inferred_effects(&mut reg, modules, &effects);
    for (index, ((module, out), imported)) in modules
        .iter()
        .zip(&mut per_module)
        .zip(&imported)
        .enumerate()
    {
        activate_module_context(&reg, module);
        *reg.inferred_rows.borrow_mut() = effects.proven(index);
        imported.install(&reg);
        for (alias, signature) in reg.imported_fns.borrow_mut().iter_mut() {
            if signature.effects.is_some() {
                continue;
            }
            if let Some((provider, name)) = imports
                .get(index)
                .and_then(|imports| imports.get(alias))
                .and_then(ImportedOrigin::source)
            {
                if let (Some(home), Some(def)) = (
                    modules
                        .iter()
                        .position(|module| std::ptr::eq(*module, provider)),
                    named_callable(provider, name),
                ) {
                    signature.effects = effects
                        .row(home, def.span)
                        .and_then(|row| row.proven().cloned());
                }
            }
        }
        let mut env = imported.env();
        for decl in &module.decls {
            check_decl(decl, &reg, &mut env, out);
        }
    }
    (per_module, effects)
}

/// Infer effect rows for the callers that need the rows but not the findings:
/// single-file `check`, `sema assure`'s CLI grade gate, and `ensure total` at
/// load time.
///
/// This is [`check_and_infer`]'s own front half, not a cheaper imitation of it.
/// Feeding effect inference an empty return-type map used to be that imitation,
/// and it made `sema assure` demand rows on callers `sema check` was happy with
/// the moment a module-private `-> T` was omitted.
pub fn infer_effects(modules: &[&Module]) -> EffectSummary {
    infer(modules, &[]).effects
}

pub(crate) fn infer_effects_with_imports(
    modules: &[&Module],
    imports: &[ImportedNames],
) -> EffectSummary {
    infer(modules, imports).effects
}

/// Everything the two inference passes produce, in the order they run.
struct Inference {
    reg: Registry,
    /// Findings from return-type inference, per module. Row-only callers drop
    /// them; `check_and_infer` keeps walking into the same vectors.
    per_module: Vec<Vec<Finding>>,
    /// Dimension facts each module imports, resolved once.
    imported: Vec<ImportedTypes>,
    effects: EffectSummary,
}

/// Build the registry, infer every omitted `-> T`, then solve the effect rows
/// against those return types.
///
/// The ordering is the whole point and it lives here once. §3.1 return-type
/// inference must complete before §3.6 effect inference starts, because an
/// unresolved return type turns a subsequent method call into an unresolvable
/// callee, which inference reports as `Unknown` rather than pure — and
/// `Unknown` is exactly what governance turns into "declare a row here". A
/// second copy of this ordering elsewhere would be free to drift; there is no
/// second copy.
fn infer(modules: &[&Module], imports: &[ImportedNames]) -> Inference {
    let mut reg = build_registry(modules);
    // Callable signatures and inferred returns belong to their defining module.
    // Imported providers outside the checked project still get a separate scope.
    for names in imports {
        for origin in names.values() {
            origin.register_functions(&mut reg);
        }
    }
    let module_indices = modules
        .iter()
        .enumerate()
        .map(|(index, module)| (module_identity(module), index))
        .collect::<BTreeMap<_, _>>();
    let mut per_module = vec![Vec::new(); modules.len()];
    let mut imported = modules
        .iter()
        .enumerate()
        .map(|(index, _)| ImportedTypes::resolve_functions(imports.get(index), &reg))
        .collect::<Vec<_>>();
    let mut globals = vec![None; modules.len()];
    let mut external_globals = BTreeMap::new();
    for index in import_dependency_order(modules.len(), imports, &module_indices) {
        let module = modules[index];
        let values = ImportedTypes::resolve_values(
            imports.get(index),
            &reg,
            &module_indices,
            &globals,
            &mut external_globals,
        );
        imported[index].values = values;
        activate_module_context(&reg, module);
        imported[index].install(&reg);
        infer_module_returns(module, &mut reg, &imported[index], &mut per_module[index]);
        // Provider globals see their own imports and newly inferred local returns.
        let mut env = imported[index].env();
        let mut discarded = Vec::new();
        for declaration in &module.decls {
            if let DeclKind::Stmt(statement) = &declaration.kind {
                check_stmt(statement, &reg, None, &mut env, &mut discarded);
            }
        }
        globals[index] = Some(env);
    }
    // Effect inference then walks every body once with the same registry and
    // the same return types, recording the demand each call resolves to
    // (§3.6; the lattice lives in `crate::effect_infer`).
    let effects = infer_effect_rows(modules, &mut reg, &imported, imports);
    Inference {
        reg,
        per_module,
        imported,
        effects,
    }
}

/// Providers precede consumers; cycles are diagnosed separately and retain
/// unknown value types instead of borrowing an unrelated module's binding.
fn import_dependency_order(
    count: usize,
    imports: &[ImportedNames],
    indices: &BTreeMap<usize, usize>,
) -> Vec<usize> {
    let mut incoming = vec![0; count];
    let mut consumers = vec![Vec::new(); count];
    for (index, names) in imports.iter().take(count).enumerate() {
        let providers = names
            .values()
            .filter_map(ImportedOrigin::source)
            .filter_map(|(provider, _)| indices.get(&module_identity(provider)).copied())
            .collect::<BTreeSet<_>>();
        for provider in providers {
            incoming[index] += 1;
            consumers[provider].push(index);
        }
    }
    let mut ready = incoming
        .iter()
        .enumerate()
        .filter_map(|(index, degree)| (*degree == 0).then_some(index))
        .collect::<std::collections::VecDeque<_>>();
    let mut order = Vec::with_capacity(count);
    while let Some(index) = ready.pop_front() {
        order.push(index);
        for consumer in &consumers[index] {
            incoming[*consumer] -= 1;
            if incoming[*consumer] == 0 {
                ready.push_back(*consumer);
            }
        }
    }
    order.extend(
        incoming
            .iter()
            .enumerate()
            .filter_map(|(index, degree)| (*degree != 0).then_some(index)),
    );
    order
}

fn activate_module_context(reg: &Registry, module: &Module) {
    reg.function_module.set(module_identity(module));
    *reg.namespaces.borrow_mut() = namespace_bindings(module);
    reg.native_math.set(native_math_active(module));
    reg.native_lean.set(native_lean_active(module));
    reg.native_smt.set(native_smt_active(module));
    reg.native_cas.set(native_cas_active(module));
    reg.native_latex.set(native_latex_active(module));
    reg.native_python.set(native_python_active(module));
}

// ----------------------------------------------------------------------------
// §3.6 effect-row inference
//
// An omitted `!{...}` row is inferred, not unchecked. The lattice, the call
// graph and the fixed point live in `crate::effect_infer`. What has to live
// here is deciding *what a call is*, because that needs the registry and the
// local type environment this checker already maintains — and because deriving
// it twice is exactly the drift `crate::effect_demand` exists to prevent.
// ----------------------------------------------------------------------------

/// Build the call graph, walk every body with a recorder installed, and solve.
fn infer_effect_rows(
    modules: &[&Module],
    reg: &mut Registry,
    imported: &[ImportedTypes],
    imports: &[ImportedNames],
) -> crate::effect_infer::EffectSummary {
    use crate::effect_infer::{EffectSummary, Graph};

    let mut graph = Graph::new();
    let per_module = modules
        .iter()
        .map(|module| collect_effect_nodes(module, &mut graph))
        .collect::<Vec<_>>();

    let sink = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    for (module_index, ((module, nodes), imported)) in
        modules.iter().zip(&per_module).zip(imported).enumerate()
    {
        activate_module_context(reg, module);
        imported.install(reg);
        let mut env = TypeEnv {
            recorder: Some(Recorder {
                nodes: std::rc::Rc::new(nodes.clone()),
                module: module_index,
                node: None,
                sink: std::rc::Rc::clone(&sink),
            }),
            ..imported.env()
        };
        // The findings of this walk belong to the ordinary pass, which reports
        // them once against the real environment; only the demands matter here.
        let mut discard = Vec::new();
        for decl in &module.decls {
            record_decl(decl, reg, &mut env, &mut discard);
        }
    }

    for (node, module, callee, demand, span, source) in sink.borrow().iter() {
        // Stored aliases retain their defining callable, even before its row is
        // inferred. Lexical alias names are not graph identities.
        let target = if let Some(source) = source {
            modules
                .iter()
                .enumerate()
                .find(|(_, provider)| module_identity(provider) == source.module)
                .and_then(|(index, provider)| {
                    named_callable(provider, &source.name)
                        .and_then(|def| per_module[index].get(&def.span.start).copied())
                })
        } else {
            let (provider, name) = imports
                .get(*module)
                .and_then(|imports| imports.get(callee))
                .and_then(ImportedOrigin::source)
                .unwrap_or((modules[*module], callee.as_str()));
            named_callable(provider, name).and_then(|def| {
                let index = modules
                    .iter()
                    .position(|module| std::ptr::eq(*module, provider))?;
                per_module[index].get(&def.span.start).copied()
            })
        };
        if source.is_some()
            && target.is_none()
            && matches!(
                demand,
                crate::effect_demand::EffectDemand::Unknown(
                    crate::effect_demand::UnknownReason::InferredRow
                )
            )
        {
            // The defining provider is outside this graph. Neither the lexical
            // alias nor Graph's global by-name index may substitute a homonym.
            graph.seal(
                *node,
                crate::effect_demand::UnknownReason::DynamicDispatch,
                *span,
            );
            continue;
        }
        graph.record_resolved(*node, callee, demand, *span, target);
    }
    let rows = graph.solve();
    EffectSummary::new(
        per_module
            .iter()
            .map(|nodes| {
                nodes
                    .iter()
                    .map(|(span, node)| (*span, rows[*node].clone()))
                    .collect()
            })
            .collect(),
        graph
            .unambiguous()
            .map(|(name, node)| (name.to_string(), rows[node].clone()))
            .collect(),
    )
}

/// Give every signature that declared no row the row inference proved for it.
/// This is what turns an omitted row into real checking: from here on the five
/// demand sites see a concrete row where they used to see "undetermined", so a
/// caller that does not grant it is rejected by name.
///
/// An undetermined row installs nothing — the demand stays undetermined, which
/// is precisely what makes a caller of it undetermined as well. A declared row
/// is never overwritten: it is the ceiling, and `declared ⊇ inferred` is what
/// the demand sites then check.
fn install_inferred_effects(
    reg: &mut Registry,
    modules: &[&Module],
    effects: &crate::effect_infer::EffectSummary,
) {
    for (index, module) in modules.iter().enumerate() {
        let functions = reg
            .module_fns
            .get_mut(&module_identity(module))
            .expect("checked modules have a callable scope");
        for function in module.decls.iter().filter_map(declared_callable) {
            if let Some(row) = effects
                .row(index, function.span)
                .and_then(|row| row.proven())
            {
                let signature = functions
                    .get_mut(&function.name)
                    .expect("module callable was registered");
                if !signature.foreign {
                    signature.effects.get_or_insert_with(|| row.clone());
                }
            }
        }
    }
    for (name, inferred) in effects.named() {
        let Some(row) = inferred.proven() else {
            continue;
        };
        if let Some(signature) = reg.fns.get_mut(name) {
            signature.effects.get_or_insert_with(|| row.clone());
        }
        if let Some((owner, method)) = name.split_once('.') {
            if let Some(signature) = reg
                .methods
                .get_mut(owner)
                .and_then(|methods| methods.get_mut(method))
            {
                signature.effects.get_or_insert_with(|| row.clone());
            }
            if let Some(declared) = reg
                .service_impl_effects
                .get_mut(owner)
                .and_then(|methods| methods.get_mut(method))
            {
                declared.get_or_insert_with(|| row.clone());
            }
        }
        if let Some(op) = name.strip_prefix("operator") {
            for signature in reg.operators.iter_mut().filter(|sig| sig.op == op) {
                signature.effects.get_or_insert_with(|| row.clone());
            }
        }
    }
}

/// One graph node per callable in `module`, addressable by the name the checker
/// resolves callees to. Returns `FnDef::span.start -> node` for the recorder.
fn collect_effect_nodes(
    module: &Module,
    graph: &mut crate::effect_infer::Graph,
) -> BTreeMap<u32, usize> {
    let mut nodes = BTreeMap::new();
    for declaration in &module.decls {
        match &declaration.kind {
            // `provide` has no row slot in the grammar (§5.15); its node exists
            // so a provider body's demand is not lost, not to be annotated.
            DeclKind::Def(function) | DeclKind::Provide(function, _) => {
                add_effect_node(graph, &mut nodes, function, Some(function.name.clone()));
                collect_nested_effect_nodes(&function.body, None, graph, &mut nodes);
            }
            DeclKind::Agent(agent) => {
                let callable = &agent.callable;
                let node = graph.add();
                nodes.insert(callable.span.start, node);
                graph.bind(callable.name.clone(), node);
                graph.record(
                    node,
                    "model.invoke",
                    &crate::effect_demand::required_effects(&crate::effect_demand::Callee::Native(
                        &["model.invoke"],
                    )),
                    callable.span,
                );
                add_default_effect_nodes(graph, &mut nodes, callable, node);
                collect_nested_effect_nodes(&callable.body, None, graph, &mut nodes);
            }
            DeclKind::Circuit(circuit) => {
                let callable = &circuit.callable;
                add_effect_node(graph, &mut nodes, callable, Some(callable.name.clone()));
                collect_nested_effect_nodes(&callable.body, None, graph, &mut nodes);
            }
            DeclKind::Operator(operator) => {
                // The same synthetic definition `check_decl` walks, so the
                // recorder finds this node by the declaration's span.
                let function = operator_fn(declaration.span, operator);
                let name = function.name.clone();
                add_effect_node(graph, &mut nodes, &function, Some(name));
                collect_nested_effect_nodes(&operator.body, None, graph, &mut nodes);
            }
            DeclKind::Impl(implementation) => {
                let owner = match &implementation.for_type.kind {
                    TypeKind::Named { path, .. } => path.last().map(String::as_str),
                    _ => None,
                };
                collect_nested_effect_nodes(&implementation.items, owner, graph, &mut nodes);
            }
            DeclKind::Trait(trait_) => {
                collect_nested_effect_nodes(&trait_.body, Some(&trait_.name), graph, &mut nodes)
            }
            DeclKind::Struct(structure) => collect_nested_effect_nodes(
                &structure.items,
                Some(&structure.name),
                graph,
                &mut nodes,
            ),
            DeclKind::Enum(enumeration) => collect_nested_effect_nodes(
                &enumeration.items,
                Some(&enumeration.name),
                graph,
                &mut nodes,
            ),
            DeclKind::Suite(suite) => {
                let owner = (suite.kw == SuiteKind::Component).then_some(suite.name.as_str());
                collect_nested_effect_nodes(&suite.body, owner, graph, &mut nodes)
            }
            DeclKind::Bridge(bridge) => {
                collect_nested_effect_nodes(&bridge.items, None, graph, &mut nodes)
            }
            DeclKind::Test { body, .. } => {
                collect_nested_effect_nodes(body, None, graph, &mut nodes)
            }
            DeclKind::Stmt(statement) => collect_nested_effect_nodes(
                std::slice::from_ref(statement),
                None,
                graph,
                &mut nodes,
            ),
            _ => {}
        }
    }
    nodes
}

/// Add one callable. `name` is how calls address it; a callable nothing can
/// name is still a node, so its own body is inferred.
fn add_effect_node(
    graph: &mut crate::effect_infer::Graph,
    nodes: &mut BTreeMap<u32, usize>,
    function: &FnDef,
    name: Option<String>,
) {
    let node = graph.add();
    nodes.insert(function.span.start, node);
    if let Some(name) = name {
        graph.bind(name, node);
    }
    add_default_effect_nodes(graph, nodes, function, node);
    // Bodies nothing can analyse: `ported def ... from "..."` is foreign,
    // `sig_only` declares no body here, and `simulate`/`by <model>` is generated
    // at run time. Whatever they declared stands; undeclared, they are
    // undetermined — never pure.
    if function.from.is_some() || function.sig_only || function.simulate || function.by.is_some() {
        graph.seal(
            node,
            crate::effect_demand::UnknownReason::ForeignBoundary,
            function.span,
        );
    }
}
fn add_default_effect_nodes(
    graph: &mut crate::effect_infer::Graph,
    nodes: &mut BTreeMap<u32, usize>,
    function: &FnDef,
    owner: usize,
) {
    for param in &function.params {
        if let Some(default) = &param.default {
            let node = graph.add();
            nodes.insert(default.span.start, node);
            graph.record_resolved(
                owner,
                "<parameter default>",
                &crate::effect_demand::EffectDemand::Unknown(
                    crate::effect_demand::UnknownReason::InferredRow,
                ),
                default.span,
                Some(node),
            );
        }
    }
}

/// Callables declared inside a block. `owner` names the type whose method table
/// the block's direct `def`s belong to; anything deeper is a local definition
/// with no addressable name.
fn collect_nested_effect_nodes(
    block: &[Stmt],
    owner: Option<&str>,
    graph: &mut crate::effect_infer::Graph,
    nodes: &mut BTreeMap<u32, usize>,
) {
    let nested = |block: &[Stmt], graph: &mut _, nodes: &mut _| {
        collect_nested_effect_nodes(block, None, graph, nodes)
    };
    for statement in block {
        match &statement.kind {
            StmtKind::Def(function) => {
                let name = owner.map(|owner| format!("{owner}.{}", function.name));
                add_effect_node(graph, nodes, function, name);
                nested(&function.body, graph, nodes);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    nested(body, graph, nodes);
                }
                if let Some(body) = else_ {
                    nested(body, graph, nodes);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. }
            | StmtKind::Directive {
                body: Some(body), ..
            } => nested(body, graph, nodes),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    nested(&arm.body, graph, nodes);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                nested(body, graph, nodes);
                for arm in excepts {
                    nested(&arm.body, graph, nodes);
                }
            }
            _ => {}
        }
    }
}

/// [`check_decl`] for the inference walk. Agent, `provide`, bridge, `test` and
/// suites other than services/components are not type-checked today, but calls
/// in them are real demand, so inference walks them. Findings are discarded by
/// the caller, so this widens inference without widening what is reported.
fn record_decl(decl: &Decl, reg: &Registry, env: &mut TypeEnv, out: &mut Vec<Finding>) {
    match &decl.kind {
        DeclKind::Agent(agent) => {
            check_fn_body(&agent.callable, &agent.callable.body, reg, None, env, out)
        }
        DeclKind::Provide(provider, _) => {
            check_fn_body(provider, &provider.body, reg, None, env, out)
        }
        DeclKind::Bridge(bridge) => check_block(&bridge.items, reg, None, &mut env.clone(), out),
        DeclKind::Test { body, .. } => check_block(body, reg, None, &mut env.clone(), out),
        DeclKind::Suite(suite)
            if !matches!(suite.kw, SuiteKind::Service | SuiteKind::Component) =>
        {
            check_block(&suite.body, reg, None, &mut env.clone(), out)
        }
        _ => check_decl(decl, reg, env, out),
    }
}

/// Local name -> builtin namespace for `module`, resolved the way the runtime
/// resolves `x.op(...)`: the ambient prelude namespaces bind their own name,
/// the stdlib modules bind theirs only once imported (under that name or an
/// alias), and anything the module binds itself wins over both.
fn namespace_bindings(module: &Module) -> BTreeMap<String, String> {
    let mut bound = crate::prelude::NAMESPACES
        .iter()
        .map(|namespace| ((*namespace).to_string(), (*namespace).to_string()))
        .collect::<BTreeMap<String, String>>();
    let mut shadowed = BTreeSet::new();
    let shadow = |name: &str, shadowed: &mut BTreeSet<String>| {
        shadowed.insert(name.to_string());
    };
    for declaration in &module.decls {
        match &declaration.kind {
            DeclKind::Import {
                module: path,
                names,
                alias,
                ..
            } => {
                // `from a.b import N [as M]` binds names, never a namespace.
                if let Some(names) = names {
                    for (name, alias) in names {
                        shadow(alias.as_ref().unwrap_or(name), &mut shadowed);
                    }
                    continue;
                }
                let stem = match path.as_slice() {
                    [stem] => stem,
                    [package, stem] if package == "std" => stem,
                    _ => {
                        if let Some(local) = alias.as_ref().or_else(|| path.last()) {
                            shadow(local, &mut shadowed);
                        }
                        continue;
                    }
                };
                let local = alias.clone().unwrap_or_else(|| stem.clone());
                match crate::prelude::is_stdlib_module(stem) {
                    true => {
                        bound.insert(local, stem.clone());
                    }
                    false => shadow(&local, &mut shadowed),
                }
            }
            DeclKind::Def(function) | DeclKind::Provide(function, _) => {
                shadow(&function.name, &mut shadowed)
            }
            DeclKind::Agent(agent) => shadow(&agent.callable.name, &mut shadowed),
            DeclKind::Circuit(circuit) => shadow(&circuit.callable.name, &mut shadowed),
            DeclKind::Struct(structure) => shadow(&structure.name, &mut shadowed),
            DeclKind::Enum(enumeration) => shadow(&enumeration.name, &mut shadowed),
            DeclKind::Trait(trait_) | DeclKind::Suite(trait_) => {
                shadow(&trait_.name, &mut shadowed)
            }
            DeclKind::Model { name, .. } => shadow(name, &mut shadowed),
            DeclKind::Bridge(bridge) => shadow(&bridge.name, &mut shadowed),
            DeclKind::Equation(equation) => shadow(&equation.name, &mut shadowed),
            DeclKind::Stmt(statement) => {
                for name in bound.keys().cloned().collect::<Vec<_>>() {
                    if stmt_binds_name(statement, &name) {
                        shadowed.insert(name);
                    }
                }
            }
            _ => {}
        }
    }
    bound.retain(|name, _| !shadowed.contains(name));
    bound
}

/// The builtin namespace a bare receiver dispatches to, or `None` when a value
/// binds the name. Mirrors the runtime's order: a binding always wins over the
/// ambient namespace, and only unbound names reach the prelude.
fn resolved_namespace(name: &str, env: &TypeEnv, reg: &Registry) -> Option<String> {
    if let Some(NativeValue::Namespace(module)) = env.native_values.get(name) {
        return Some(module.label().to_string());
    }
    if env.locals.contains_key(name) {
        return None;
    }
    reg.namespaces.borrow().get(name).cloned()
}

fn known_native_value(value: &Expr, env: &TypeEnv, reg: &Registry) -> Option<NativeValue> {
    use crate::native_registry as native;
    match &value.kind {
        ExprKind::Name(name) => {
            if let Some(value) = env.native_values.get(name) {
                return Some(value.clone());
            }
            if env.locals.contains_key(name)
                || reg.function(name).is_some()
                || reg.types.contains(name)
                || reg.imported_fns.borrow().contains_key(name)
            {
                return None;
            }
            if let Some(row) = native::builtin_member(name) {
                return Some(NativeValue::Callable(row, None));
            }
            let namespace = resolved_namespace(name, env, reg)?;
            native::all()
                .find(|row| {
                    row.module.label() == namespace
                        && !matches!(
                            row.module,
                            native::NativeModule::Receiver(_)
                                | native::NativeModule::Builtin
                                | native::NativeModule::Equation
                        )
                })
                .map(|row| NativeValue::Namespace(row.module))
        }
        ExprKind::Attr { obj, name } => {
            match known_native_value(obj, env, reg) {
                Some(NativeValue::Namespace(module)) => {
                    return native::namespace_member(module.label(), name)
                        .map(|row| NativeValue::Callable(row, None))
                }
                Some(NativeValue::Embedded(members)) => {
                    return members.get(name).cloned().flatten()
                }
                _ => {}
            }
            if let Some(qualified) = callable_name(value, env) {
                if let Some(value) = env.native_values.get(qualified.as_ref()) {
                    return Some(value.clone());
                }
            }
            if let ExprKind::Name(ty) = &obj.kind {
                if name == "parse" && !env.locals.contains_key(ty) && reg.structs.contains_key(ty) {
                    return native::receiver_member("StructType", name)
                        .map(|row| NativeValue::Callable(row, None));
                }
            }
            let ty = infer_expr(obj, reg, env);
            if matches!(ty, Base::Tensor { .. }) {
                return native::receiver_member("Tensor", name)
                    .map(|row| NativeValue::Callable(row, None));
            }
            let receiver = match &ty {
                Base::Str => "str",
                Base::Bytes => "bytes",
                Base::List | Base::ListOf(_) => "list",
                Base::Dict | Base::DictOf(_, _) => "dict",
                Base::Quantity(_) => "Quantity",
                Base::Named(name) if name.starts_with("Task[") => "Task",
                Base::Named(name) if !reg.structs.contains_key(name) => name,
                _ => return None,
            };
            native::receiver_member(receiver, name).map(|row| NativeValue::Callable(row, None))
        }
        _ => None,
    }
}

/// Capture only stored bound values: direct-call lookups do not allocate an
/// extra receiver type, while aliases retain the type at binding time.
fn capture_native_value(value: &Expr, env: &TypeEnv, reg: &Registry) -> Option<NativeValue> {
    let native = known_native_value(value, env, reg)?;
    match (&value.kind, native) {
        (ExprKind::Attr { obj, .. }, NativeValue::Callable(row, _))
            if matches!(
                row.module,
                crate::native_registry::NativeModule::Receiver(_)
            ) =>
        {
            Some(NativeValue::Callable(
                row,
                Some(std::rc::Rc::new(infer_expr(obj, reg, env))),
            ))
        }
        (_, native) => Some(native),
    }
}

/// Which method table `obj.m(...)` dispatches to, from the receiver's static
/// type.
///
/// `Any` is deliberately [`MethodOwner::Unresolved`]: the checker did not
/// establish a type, so it cannot claim the method is the pure builtin of that
/// name — the receiver could be a user value, or a namespace handle held in a
/// variable. Only a receiver the checker *did* narrow to a builtin base is a
/// builtin method, because those dispatch through the prelude, where the
/// builtin table is the authority.
enum MethodOwner<'a> {
    Builtin,
    Named(&'a str),
    Unresolved,
}

fn method_owner(ty: &Base) -> MethodOwner<'_> {
    match ty {
        Base::Str
        | Base::Bytes
        | Base::List
        | Base::ListOf(_)
        | Base::TraitList(_)
        | Base::Dict
        | Base::DictOf(..)
        | Base::Tuple
        | Base::TupleOf(_)
        | Base::FiniteSet
        | Base::SetOf(_)
        | Base::Int
        | Base::Float
        | Base::Rational
        | Base::Bool
        | Base::None
        | Base::Tensor { .. }
        | Base::Option(_)
        | Base::Result(..)
        | Base::Signal(_) => MethodOwner::Builtin,
        Base::Named(name) | Base::Trait(name) => MethodOwner::Named(name),
        // Quantity methods are native (`crate::domains`), not a declared table.
        Base::Quantity(_) => MethodOwner::Named("quantity"),
        // A type variable with exactly one bound can only be that trait, so its
        // methods are that trait's. More than one bound names no single table.
        Base::TypeVar { bounds, .. } => match bounds.as_slice() {
            [bound] => MethodOwner::Named(bound),
            _ => MethodOwner::Unresolved,
        },
        Base::Any | Base::Union(_) | Base::Function { .. } => MethodOwner::Unresolved,
    }
}

/// Record the effect demand of `obj.method(...)`.
fn check_method_effects(
    span: sema_core::span::Span,
    receiver: &Expr,
    method: &str,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    use crate::effect_demand::{required_effects, Callee};

    let (callee, demand) = match method_owner(&infer_expr(receiver, reg, env)) {
        MethodOwner::Builtin => (
            method.to_string(),
            required_effects(&Callee::Builtin { name: method }),
        ),
        MethodOwner::Named(owner) => {
            let callee = format!("{owner}.{method}");
            match reg.methods.get(owner).and_then(|table| table.get(method)) {
                Some(signature) => (
                    callee,
                    required_effects(&Callee::user_fn(
                        signature.effects.as_ref(),
                        signature.foreign,
                    )),
                ),
                // The type is known but declares no such method: a builtin
                // method on a user value, or a typo the type checker reports
                // elsewhere. Either way the demand is not established.
                None => (callee, required_effects(&Callee::Dynamic)),
            }
        }
        MethodOwner::Unresolved => (method.to_string(), required_effects(&Callee::Dynamic)),
    };
    check_required_effects(span, &callee, &demand, env, out);
}

// ----------------------------------------------------------------------------
// §3.1 return-type inference
//
// A module-private `def` may omit `-> T`; an exported one may not. The rules,
// their edge cases, and the wording of every refusal live in
// `crate::return_inference` — this is the engine that applies them, reusing the
// registry and `infer_expr` so there is exactly one type lattice in the tree.
// ----------------------------------------------------------------------------

/// Resolve every top-level `def` that omits `-> T`. Inferred returns remain in
/// that module's own signature table for effect inference and final checking.
fn infer_module_returns(
    module: &Module,
    reg: &mut Registry,
    imported: &ImportedTypes,
    out: &mut Vec<Finding>,
) {
    use crate::return_inference::{classify, required_message, Inferability, Required};

    let surface = crate::visibility::surface(module);
    let mut candidates: Vec<&FnDef> = Vec::new();
    for declaration in &module.decls {
        let DeclKind::Def(function) = &declaration.kind else {
            continue;
        };
        if function.ret.is_some() {
            continue;
        }
        match classify(function, surface.public.contains(&function.name)) {
            Inferability::Infer => candidates.push(function),
            Inferability::Opaque => {}
            Inferability::Required(reason) => {
                out.push((function.span, required_message(&function.name, reason)))
            }
        }
    }
    if candidates.is_empty() {
        return;
    }

    let (order, recursive) = inference_order(&candidates);
    for function in &candidates {
        if recursive.contains(&function.name) {
            out.push((
                function.span,
                required_message(&function.name, Required::Recursive),
            ));
        }
    }

    // Module-level bindings, so a helper reading a top-level constant infers
    // the same type the ordinary pass would give it. Collected up front rather
    // than incrementally, because inference visits callees before callers and
    // therefore does not follow source order.
    let mut globals = imported.env();
    let mut discarded = Vec::new();
    for declaration in &module.decls {
        if let DeclKind::Stmt(statement) = &declaration.kind {
            check_stmt(statement, reg, None, &mut globals, &mut discarded);
        }
    }

    // Callees first, with each return published only in its defining scope.
    for name in order {
        let function = candidates
            .iter()
            .find(|candidate| candidate.name == name)
            .expect("ordered names come from `candidates`");
        let Some(ret) = infer_def_return(function, reg, &globals, out) else {
            continue;
        };
        reg.function_mut(&name)
            .expect("module callable was registered before return inference")
            .ret = ret;
    }
}

/// Split the candidates into an inference order (callees before callers) and
/// the members of every cycle, which cannot be inferred at all.
///
/// Only candidate-to-candidate edges exist: a def that declares its return type
/// is already resolved, so it terminates any chain that reaches it. That is why
/// annotating one member of a cycle is enough to free the rest.
fn inference_order(candidates: &[&FnDef]) -> (Vec<String>, BTreeSet<String>) {
    let names: BTreeSet<&str> = candidates
        .iter()
        .map(|candidate| candidate.name.as_str())
        .collect();
    let edges: BTreeMap<&str, Vec<&str>> = candidates
        .iter()
        .map(|candidate| {
            let called = crate::return_inference::callees(candidate);
            let reachable = names
                .iter()
                .copied()
                .filter(|name| called.contains(*name))
                .collect();
            (candidate.name.as_str(), reachable)
        })
        .collect();

    let mut order = Vec::new();
    let mut cyclic = BTreeSet::new();
    let mut settled = BTreeSet::new();
    let mut stack = Vec::new();
    for candidate in candidates {
        visit_callees(
            candidate.name.as_str(),
            &edges,
            &mut stack,
            &mut settled,
            &mut cyclic,
            &mut order,
        );
    }
    order.retain(|name| !cyclic.contains(name));
    (order, cyclic)
}

/// Depth-first post-order over the candidate call graph. Reaching a node that
/// is still on the stack closes a cycle, and every node from there to the top
/// of the stack is part of it.
fn visit_callees<'a>(
    node: &'a str,
    edges: &BTreeMap<&'a str, Vec<&'a str>>,
    stack: &mut Vec<&'a str>,
    settled: &mut BTreeSet<&'a str>,
    cyclic: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) {
    if let Some(entry) = stack.iter().position(|open| *open == node) {
        cyclic.extend(stack[entry..].iter().map(|name| name.to_string()));
        return;
    }
    if !settled.insert(node) {
        return;
    }
    stack.push(node);
    for callee in edges.get(node).into_iter().flatten() {
        visit_callees(callee, edges, stack, settled, cyclic, order);
    }
    stack.pop();
    order.push(node.to_string());
}

/// Unify a body's exits into one return type, or report the first disagreement
/// and give up — the signature then keeps `any`, exactly as it did before
/// inference existed, so nothing downstream is told a lie.
fn infer_def_return(
    function: &FnDef,
    reg: &Registry,
    globals: &TypeEnv,
    out: &mut Vec<Finding>,
) -> Option<Base> {
    use crate::return_inference::{
        conflict_message, fall_off_message, falls_through, mixed_return_message,
    };

    // Walk the body with the ordinary checker so locals, branches, loops, and
    // destructuring thread exactly as they do in the real pass; its findings
    // are dropped because `check_decl` walks the same body again and reports
    // them there, against the resolved return type.
    *reg.return_sites.borrow_mut() = Some(Vec::new());
    let mut discarded = Vec::new();
    check_fn_body(function, &function.body, reg, None, globals, &mut discarded);
    let sites = reg
        .return_sites
        .borrow_mut()
        .take()
        .expect("the collector installed above survives the walk");

    // `unified` is the type of the valued exits seen so far; `valueless` marks
    // a bare `return`. The two never coexist: whichever comes second is the
    // error, so the diagnostic lands where the disagreement appears.
    let mut unified: Option<Base> = None;
    let mut valueless = false;
    for (span, returned) in sites {
        let Some(returned) = returned else {
            if let Some(earlier) = &unified {
                out.push((span, mixed_return_message(&function.name, &show(earlier))));
                return None;
            }
            valueless = true;
            continue;
        };
        if valueless {
            out.push((span, mixed_return_message(&function.name, &show(&returned))));
            return None;
        }
        let Some(earlier) = unified else {
            unified = Some(returned);
            continue;
        };
        if incompatible(&earlier, &returned) {
            out.push((
                span,
                conflict_message(&function.name, &show(&earlier), &show(&returned)),
            ));
            return None;
        }
        unified = Some(Base::join(earlier, returned));
    }

    match unified {
        // Only bare `return`s, or no `return` at all: every exit yields `None`.
        None => Some(Base::None),
        // `return None` and falling off the end agree, so only a *value* is a
        // disagreement with the implicit exit.
        Some(returned) if falls_through(&function.body) && !matches!(returned, Base::None) => {
            out.push((
                function.span,
                fall_off_message(&function.name, &show(&returned)),
            ));
            None
        }
        Some(returned) => Some(returned),
    }
}

/// Whether no single type admits both, checked in both directions because
/// `conflicts_with` answers "can this value fill that slot", which is not
/// symmetric (an `int` fills a `float` slot; a `float` does not fill a
/// `rational` one).
///
/// `None` against any other known type is the exception the lattice alone
/// would let through: `None` legally fills an `Option[T]` slot, so the plain
/// test would fold a valueless exit into `Option[T]` and decide on the author's
/// behalf that they meant `Option` rather than `T | None`. A body that yields a
/// value on one path and nothing on another says which (§3.1).
///
/// `Any` is not a known type — it is the checker admitting it could not narrow
/// one — so it conflicts with nothing, here as everywhere else.
fn incompatible(left: &Base, right: &Base) -> bool {
    if matches!(left, Base::Any) || matches!(right, Base::Any) {
        return false;
    }
    if matches!(left, Base::None) != matches!(right, Base::None) {
        return true;
    }
    left.conflicts_with(right) && right.conflicts_with(left)
}

/// AST identity is private to this checking pass; it is not a persisted ID.
fn module_identity(module: &Module) -> usize {
    module as *const Module as usize
}

fn declared_callable(declaration: &Decl) -> Option<&FnDef> {
    match &declaration.kind {
        DeclKind::Def(function) => Some(function),
        DeclKind::Agent(agent) => Some(&agent.callable),
        DeclKind::Circuit(circuit) => Some(&circuit.callable),
        _ => None,
    }
}

/// Preserve the native suite field layout, including nested config groups.
/// Schemaless configs deliberately have no closed member set.
fn register_suite_fields(
    owner: &str,
    kind: SuiteKind,
    body: &[Stmt],
    types: &BTreeSet<String>,
    traits: &BTreeSet<String>,
    shapes: &mut BTreeMap<String, Vec<StructField>>,
) {
    let mut fields = Vec::new();
    for statement in body {
        match &statement.kind {
            StmtKind::Field(field) => fields.push(StructField {
                name: field.name.clone(),
                ty: base_of(&field.ty, types, traits),
                has_default: field.default.is_some(),
            }),
            StmtKind::Directive {
                name: Directive::Inject,
                body: Some(injected),
                ..
            } if kind == SuiteKind::Component => {
                for statement in injected {
                    if let StmtKind::Field(field) = &statement.kind {
                        fields.push(StructField {
                            name: field.name.clone(),
                            ty: base_of(&field.ty, types, traits),
                            has_default: false,
                        });
                    }
                }
            }
            StmtKind::Assign {
                target: AssignTarget::Name(name),
                ty,
                value,
                ..
            } if matches!(kind, SuiteKind::Config | SuiteKind::Args) => {
                fields.push(StructField {
                    name: name.clone(),
                    ty: ty
                        .as_ref()
                        .map(|ty| base_of(ty, types, traits))
                        .unwrap_or_else(|| match &value.kind {
                            ExprKind::Lit(lit) => base_of_lit(lit),
                            _ => Base::Any,
                        }),
                    has_default: true,
                });
            }
            StmtKind::Directive {
                name,
                body: Some(group),
                ..
            } if matches!(kind, SuiteKind::Config | SuiteKind::Args) && name.is_config_group() => {
                let nested = format!("{owner}.{}", name.as_str());
                register_suite_fields(&nested, kind, group, types, traits, shapes);
                fields.push(StructField {
                    name: name.as_str().to_string(),
                    ty: Base::Named(nested),
                    has_default: true,
                });
            }
            _ => {}
        }
    }
    if kind != SuiteKind::Config
        || !fields.is_empty()
        || body
            .iter()
            .any(|statement| matches!(statement.kind, StmtKind::Require(_)))
    {
        shapes.insert(owner.to_string(), fields);
    }
}

/// Keep bound component signatures through local aliases, including keyword
/// names and defaults that the general function type intentionally erases.
fn known_bound_method<'a>(
    expr: &Expr,
    env: &TypeEnv,
    reg: &'a Registry,
) -> Option<(&'a str, &'a str, &'a FnSig)> {
    let (owner, method) = match &expr.kind {
        ExprKind::Name(name) => {
            let (owner, method) = env.bound_methods.get(name)?;
            (std::borrow::Cow::Borrowed(owner.as_str()), method.as_str())
        }
        ExprKind::Attr { obj, name } => {
            let Base::Named(owner) = infer_expr(obj, reg, env) else {
                return None;
            };
            if reg.suites.get(&owner) != Some(&SuiteKind::Component)
                || reg
                    .suite_fields
                    .get(&owner)
                    .is_some_and(|fields| fields.iter().any(|field| field.name == *name))
            {
                return None;
            }
            (std::borrow::Cow::Owned(owner), name.as_str())
        }
        _ => return None,
    };
    let (owner, methods) = reg.methods.get_key_value(owner.as_ref())?;
    let (method, signature) = methods.get_key_value(method)?;
    Some((owner, method, signature))
}

fn build_registry(modules: &[&Module]) -> Registry {
    let wire_catalog = crate::service::WireCatalog::from_modules(modules.iter().copied());
    let mut fns = BTreeMap::new();
    let mut module_fns = BTreeMap::new();
    let mut operators = Vec::new();
    let mut structs = BTreeMap::new();
    let mut suite_fields = BTreeMap::new();
    let mut suites = BTreeMap::new();
    let mut enums = BTreeMap::new();
    let mut services = BTreeMap::new();
    let mut service_infos = BTreeMap::new();
    let mut container_local_services = BTreeMap::new();
    let mut enum_payloads = BTreeMap::new();
    let mut types = std::collections::BTreeSet::new();
    let mut traits = std::collections::BTreeSet::new();
    let mut supertraits: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut conformances: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let record = |ty: &str, ts: &[String], map: &mut BTreeMap<String, Vec<String>>| {
        let entries = map.entry(ty.to_string()).or_default();
        for trait_ in ts {
            if !entries.contains(trait_) {
                entries.push(trait_.clone());
            }
        }
    };

    for module in modules {
        for declaration in &module.decls {
            match &declaration.kind {
                DeclKind::Struct(structure) => {
                    types.insert(structure.name.clone());
                    record(&structure.name, &structure.traits, &mut conformances);
                }
                DeclKind::Enum(enum_) => {
                    types.insert(enum_.name.clone());
                    record(&enum_.name, &enum_.traits, &mut conformances);
                    enums.insert(
                        enum_.name.clone(),
                        enum_
                            .variants
                            .iter()
                            .map(|variant| variant.name.clone())
                            .collect(),
                    );
                }
                DeclKind::Suite(suite)
                    if matches!(
                        suite.kw,
                        SuiteKind::Component | SuiteKind::Config | SuiteKind::Args
                    ) =>
                {
                    types.insert(suite.name.clone());
                    suites.insert(suite.name.clone(), suite.kw);
                }
                DeclKind::Trait(trait_) => {
                    traits.insert(trait_.name.clone());
                    if let Some(parents) = &trait_.on {
                        supertraits.insert(trait_.name.clone(), parents.clone());
                    }
                }
                DeclKind::Impl(implementation) => {
                    if let (Some(trait_), TypeKind::Named { path, .. }) =
                        (&implementation.trait_name, &implementation.for_type.kind)
                    {
                        if let Some(ty) = path.last() {
                            record(ty, std::slice::from_ref(trait_), &mut conformances);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    for module in modules {
        let local_fns = module_fns
            .entry(module_identity(module))
            .or_insert_with(BTreeMap::new);
        for declaration in &module.decls {
            let callable = declared_callable(declaration);
            if let Some(function) = callable {
                local_fns.insert(
                    function.name.clone(),
                    fn_signature(function, &types, &traits),
                );
                continue;
            }

            if let DeclKind::Operator(operator) = &declaration.kind {
                if let [left, right] = operator.params.as_slice() {
                    operators.push(OperatorSig {
                        op: operator.op.clone(),
                        left: left
                            .ty
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        right: right
                            .ty
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        ret: operator
                            .ret
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        effects: canonical_row(&operator.effects),
                    });
                }
            }

            match &declaration.kind {
                DeclKind::Struct(structure) => {
                    structs.insert(
                        structure.name.clone(),
                        structure
                            .fields
                            .iter()
                            .map(|field| StructField {
                                name: field.name.clone(),
                                ty: base_of(&field.ty, &types, &traits),
                                has_default: field.default.is_some(),
                            })
                            .collect(),
                    );
                }
                DeclKind::Suite(suite)
                    if matches!(
                        suite.kw,
                        SuiteKind::Component | SuiteKind::Config | SuiteKind::Args
                    ) =>
                {
                    register_suite_fields(
                        &suite.name,
                        suite.kw,
                        &suite.body,
                        &types,
                        &traits,
                        &mut suite_fields,
                    );
                }
                DeclKind::Enum(enum_) => {
                    let bounds = enum_
                        .type_params
                        .iter()
                        .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
                        .collect::<BTreeMap<_, _>>();
                    for variant in &enum_.variants {
                        enum_payloads.insert(
                            (enum_.name.clone(), variant.name.clone()),
                            variant
                                .params
                                .iter()
                                .map(|parameter| {
                                    (
                                        parameter.name.clone(),
                                        parameter
                                            .ty
                                            .as_ref()
                                            .map(|ty| param_base(ty, &bounds, &types, &traits))
                                            .unwrap_or(Base::Any),
                                        parameter.default.is_some(),
                                        parameter.kind,
                                    )
                                })
                                .collect(),
                        );
                    }
                }
                DeclKind::Suite(service) if service.kw == SuiteKind::Service => {
                    let Ok(service_info) =
                        crate::service::build_service_info(service, &wire_catalog)
                    else {
                        continue;
                    };
                    let mut methods = BTreeMap::new();
                    for (method_name, method) in &service_info.methods {
                        let params = method
                            .def
                            .params
                            .iter()
                            .map(|parameter| {
                                (
                                    parameter.name.clone(),
                                    base_of(
                                        parameter.ty.as_ref().expect("validated service parameter"),
                                        &types,
                                        &traits,
                                    ),
                                    false,
                                    parameter.kind,
                                )
                            })
                            .collect();
                        let ret = base_of(
                            method.def.ret.as_ref().expect("validated service return"),
                            &types,
                            &traits,
                        );
                        let signature = FnSig {
                            params,
                            ret,
                            effects: Some(BTreeSet::from([format!(
                                "net.connect({:?})",
                                service_info.endpoint
                            )])),
                            foreign: false,
                        };
                        fns.insert(
                            format!("{}.{}", service.name, method_name),
                            signature.clone(),
                        );
                        methods.insert(method_name.clone(), signature);
                    }
                    services.insert(service.name.clone(), methods);
                    service_infos.insert(service.name.clone(), service_info);
                }
                DeclKind::Suite(container) if container.kw == SuiteKind::Container => {
                    let local_services = container
                        .body
                        .iter()
                        .filter_map(|statement| {
                            let StmtKind::Directive {
                                name, args, kwargs, ..
                            } = &statement.kind
                            else {
                                return None;
                            };
                            if name != &Directive::Bind
                                || !matches!(
                                    kwargs.iter().find(|(name, _)| name == "="),
                                    Some((_, Expr {
                                        kind: ExprKind::Name(provider),
                                        ..
                                    })) if provider == "local"
                                )
                            {
                                return None;
                            }
                            match args.first() {
                                Some(Expr {
                                    kind: ExprKind::Name(service),
                                    ..
                                }) => Some(service.clone()),
                                _ => None,
                            }
                        })
                        .collect();
                    container_local_services.insert(container.name.clone(), local_services);
                }
                _ => {}
            }
        }
    }

    let mut service_impl_effects =
        BTreeMap::<String, BTreeMap<String, Option<BTreeSet<String>>>>::new();
    for module in modules {
        for declaration in &module.decls {
            let DeclKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            if implementation.trait_name.is_some() {
                continue;
            }
            let TypeKind::Named { path, args } = &implementation.for_type.kind else {
                continue;
            };
            let Some(service_name) = path.last().filter(|_| args.is_empty()) else {
                continue;
            };
            if !service_infos.contains_key(service_name) {
                continue;
            }
            let methods = service_impl_effects
                .entry(service_name.clone())
                .or_default();
            for statement in &implementation.items {
                if let StmtKind::Def(method) = &statement.kind {
                    methods.insert(method.name.clone(), canonical_row(&method.effects));
                }
            }
        }
    }
    // Trait method signatures, resolved through supertraits so an `impl`
    // method may inherit the nearest declaration (§3.9). Lowered last, once
    // `types`/`traits` name every declared type.
    let mut trait_returns = BTreeMap::new();
    for module in modules {
        for declaration in &module.decls {
            let DeclKind::Trait(trait_) = &declaration.kind else {
                continue;
            };
            for statement in &trait_.body {
                let StmtKind::Def(method) = &statement.kind else {
                    continue;
                };
                let Some(declared) = &method.ret else {
                    continue;
                };
                trait_returns.insert(
                    (trait_.name.clone(), method.name.clone()),
                    base_of(declared, &types, &traits),
                );
            }
        }
    }
    // Method signatures per owning type, from `impl`/`trait`/`struct`/`enum`
    // bodies. Effect inference resolves `obj.m(...)` through this table; without
    // it a method call is invisible demand, which inference would have to read
    // as purity. Trait methods are folded in first so an `impl` overrides them.
    let mut methods: BTreeMap<String, BTreeMap<String, FnSig>> = BTreeMap::new();
    for module in modules {
        for declaration in &module.decls {
            let (owner, items) = match &declaration.kind {
                DeclKind::Trait(trait_) => (Some(trait_.name.as_str()), &trait_.body),
                DeclKind::Struct(structure) => (Some(structure.name.as_str()), &structure.items),
                DeclKind::Enum(enumeration) => {
                    (Some(enumeration.name.as_str()), &enumeration.items)
                }
                DeclKind::Suite(suite) if suite.kw == SuiteKind::Component => {
                    (Some(suite.name.as_str()), &suite.body)
                }
                DeclKind::Impl(implementation) => match &implementation.for_type.kind {
                    TypeKind::Named { path, .. } => {
                        (path.last().map(String::as_str), &implementation.items)
                    }
                    _ => (None, &implementation.items),
                },
                _ => continue,
            };
            let Some(owner) = owner else { continue };
            for statement in items {
                let StmtKind::Def(method) = &statement.kind else {
                    continue;
                };
                if suites.get(owner) == Some(&SuiteKind::Component) {
                    let mut signature = fn_signature(method, &types, &traits);
                    signature.foreign |= method.sig_only;
                    if method
                        .params
                        .first()
                        .is_some_and(|param| param.name == "self")
                    {
                        signature.params.remove(0);
                    }
                    methods
                        .entry(owner.to_string())
                        .or_default()
                        .insert(method.name.clone(), signature);
                    continue;
                }
                methods.entry(owner.to_string()).or_default().insert(
                    method.name.clone(),
                    FnSig {
                        params: method
                            .params
                            .iter()
                            .map(|parameter| {
                                (
                                    parameter.name.clone(),
                                    parameter
                                        .ty
                                        .as_ref()
                                        .map(|ty| base_of(ty, &types, &traits))
                                        .unwrap_or(Base::Any),
                                    parameter.default.is_some(),
                                    parameter.kind,
                                )
                            })
                            .collect(),
                        ret: method
                            .ret
                            .as_ref()
                            .map(|ty| base_of(ty, &types, &traits))
                            .unwrap_or(Base::Any),
                        effects: canonical_row(&method.effects),
                        foreign: method.from.is_some() || method.sig_only,
                    },
                );
            }
        }
    }

    inherit_supertrait_returns(&supertraits, &mut trait_returns);

    Registry {
        fns,
        module_fns,
        function_module: std::cell::Cell::new(
            modules.first().map_or(0, |module| module_identity(module)),
        ),
        operators,
        structs,
        suite_fields,
        suites,
        services,
        service_infos,
        container_local_services,
        service_impl_effects,
        wire_catalog,
        enums,
        enum_payloads,
        types,
        traits,
        supertraits,
        conformances,
        native_math: std::cell::Cell::new(false),
        native_lean: std::cell::Cell::new(false),
        native_smt: std::cell::Cell::new(false),
        native_cas: std::cell::Cell::new(false),
        native_latex: std::cell::Cell::new(false),
        native_python: std::cell::Cell::new(false),
        trait_returns,
        return_sites: std::cell::RefCell::new(None),
        methods,
        namespaces: std::cell::RefCell::new(BTreeMap::new()),
        inferred_rows: std::cell::RefCell::new(BTreeMap::new()),
        imported_fns: std::cell::RefCell::new(BTreeMap::new()),
    }
}

/// The checker's view of a callable's declared signature.
fn fn_signature(function: &FnDef, types: &NameSet, traits: &NameSet) -> FnSig {
    let bounds = function
        .type_params
        .iter()
        .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
        .collect::<BTreeMap<_, _>>();
    let injected = crate::decorator::inject_targets(function)
        .unwrap_or_default()
        .into_iter()
        .map(|(index, _)| index)
        .collect::<std::collections::BTreeSet<_>>();
    let params = function
        .params
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            (
                parameter.name.clone(),
                parameter
                    .ty
                    .as_ref()
                    .map(|ty| param_base(ty, &bounds, types, traits))
                    .unwrap_or(Base::Any),
                parameter.default.is_some() || injected.contains(&index),
                parameter.kind,
            )
        })
        .collect();
    let ret = function
        .ret
        .as_ref()
        .map(|ty| param_base(ty, &bounds, types, traits))
        .unwrap_or(Base::Any);
    FnSig {
        params,
        ret,
        effects: canonical_row(&function.effects),
        foreign: function.from.is_some(),
    }
}

/// What one module's `from M import N [as A]` statements bind: local name ->
/// its resolved source binding, supplemental native signature, or embedded
/// namespace surface. Import resolution belongs to `crate::check`; spelling
/// alone never establishes a supplemental native identity.
#[derive(Clone)]
pub enum ImportedOrigin<'a> {
    Source(&'a Module, String),
    Native(&'static crate::native_registry::NativeSignature),
    Namespace(std::rc::Rc<BTreeMap<String, ImportedOrigin<'a>>>),
}
impl<'a> ImportedOrigin<'a> {
    fn register_functions(&self, reg: &mut Registry) {
        match self {
            Self::Source(provider, _) => reg.register_function_scope(provider),
            Self::Namespace(members) => {
                for value in members.values() {
                    value.register_functions(reg);
                }
            }
            Self::Native(_) => {}
        }
    }
    fn source(&self) -> Option<(&'a Module, &str)> {
        match self {
            Self::Source(module, name) => Some((module, name)),
            _ => None,
        }
    }
}
pub type ImportedNames<'a> = BTreeMap<String, ImportedOrigin<'a>>;

/// Resolved module-local imports: quantity-bearing values and complete callable
/// signatures. Other imported values stay conservatively unknown.
#[derive(Default)]
struct ImportedTypes {
    values: BTreeMap<String, Base>,
    fns: BTreeMap<String, FnSig>,
    native: BTreeMap<String, NativeValue>,
}

fn named_callable<'a>(module: &'a Module, name: &str) -> Option<&'a FnDef> {
    module.decls.iter().rev().find_map(|decl| match &decl.kind {
        DeclKind::Def(def) | DeclKind::Provide(def, _) if def.name == name => Some(def.as_ref()),
        DeclKind::Agent(agent) if agent.callable.name == name => Some(&agent.callable),
        DeclKind::Circuit(circuit) if circuit.callable.name == name => Some(&circuit.callable),
        _ => None,
    })
}

impl ImportedTypes {
    fn resolve_functions(imports: Option<&ImportedNames>, reg: &Registry) -> Self {
        let mut imported = Self::default();
        fn value(origin: &ImportedOrigin) -> Option<NativeValue> {
            match origin {
                ImportedOrigin::Native(row) => Some(NativeValue::Callable(row, None)),
                ImportedOrigin::Namespace(members) => {
                    Some(NativeValue::Embedded(std::rc::Rc::new(
                        members
                            .iter()
                            .map(|(name, origin)| (name.clone(), value(origin)))
                            .collect(),
                    )))
                }
                ImportedOrigin::Source(provider, name) => {
                    named_callable(provider, name).map(|_| {
                        NativeValue::Source(std::rc::Rc::new(SourceCallable {
                            module: module_identity(provider),
                            name: name.clone(),
                        }))
                    })
                }
            }
        }
        for (local, origin) in imports.into_iter().flatten() {
            if let Some((provider, name)) = origin.source() {
                if let Some(function) = named_callable(provider, name) {
                    imported.fns.insert(
                        local.clone(),
                        fn_signature(function, &reg.types, &reg.traits),
                    );
                }
            }
            if let Some(value) = value(origin) {
                imported.native.insert(local.clone(), value);
            }
        }
        imported
    }

    fn resolve_values(
        imports: Option<&ImportedNames>,
        reg: &Registry,
        module_indices: &BTreeMap<usize, usize>,
        globals: &[Option<TypeEnv>],
        external_globals: &mut BTreeMap<usize, TypeEnv>,
    ) -> BTreeMap<String, Base> {
        let mut values = BTreeMap::new();
        for (local, origin) in imports.into_iter().flatten() {
            let Some((provider, name)) = origin.source() else {
                continue;
            };
            if named_callable(provider, name).is_some() {
                continue;
            }
            let key = module_identity(provider);
            let ty = if let Some(index) = module_indices.get(&key) {
                globals[*index]
                    .as_ref()
                    .map(|env| env.get(name))
                    .unwrap_or(Base::Any)
            } else {
                // Embedded providers are not checked project modules. Their
                // direct globals still use their own declarations/native scope.
                let env = external_globals.entry(key).or_insert_with(|| {
                    activate_module_context(reg, provider);
                    Self::default().install(reg);
                    let mut env = TypeEnv::default();
                    let mut discarded = Vec::new();
                    for declaration in &provider.decls {
                        if let DeclKind::Stmt(statement) = &declaration.kind {
                            check_stmt(statement, reg, None, &mut env, &mut discarded);
                        }
                    }
                    env
                });
                env.get(name)
            };
            if mentions_quantity(&ty) {
                values.insert(local.clone(), ty);
            }
        }
        values
    }

    /// A module's top-level environment before its own declarations run.
    fn env(&self) -> TypeEnv {
        TypeEnv {
            locals: self
                .values
                .iter()
                .map(|(name, ty)| (name.clone(), ty.clone()))
                .chain(
                    self.native
                        .iter()
                        .filter(|(name, _)| !name.contains('.'))
                        .map(|(name, _)| (name.clone(), Base::Any)),
                )
                .collect(),
            native_values: self.native.clone(),
            ..TypeEnv::default()
        }
    }

    /// Make these callables the ones the registry answers for the module about
    /// to be walked.
    fn install(&self, reg: &Registry) {
        *reg.imported_fns.borrow_mut() = self.fns.clone();
    }
}

/// Copy each supertrait's method returns down onto its subtraits, so
/// `(Sub, method)` answers even when only `Super` declares it. The nearest
/// declaration wins, so an entry a subtrait already has is never overwritten.
/// Bounded by `supertraits.len()` passes, which is what a chain of that depth
/// needs and what a cycle (rejected elsewhere) cannot exceed.
fn inherit_supertrait_returns(
    supertraits: &BTreeMap<String, Vec<String>>,
    returns: &mut BTreeMap<(String, String), Base>,
) {
    for _ in 0..supertraits.len() {
        let mut added = Vec::new();
        for (subtrait, parents) in supertraits {
            for parent in parents {
                for ((owner, method), ret) in returns.iter() {
                    if owner == parent && !returns.contains_key(&(subtrait.clone(), method.clone()))
                    {
                        added.push(((subtrait.clone(), method.clone()), ret.clone()));
                    }
                }
            }
        }
        if added.is_empty() {
            return;
        }
        returns.extend(added);
    }
}

type NameSet = std::collections::BTreeSet<String>;

fn base_of(ty: &Type, types: &NameSet, traits: &NameSet) -> Base {
    lower_type(ty, None, types, traits)
}

fn param_base(
    ty: &Type,
    bounds: &BTreeMap<String, Vec<String>>,
    types: &NameSet,
    traits: &NameSet,
) -> Base {
    lower_type(ty, Some(bounds), types, traits)
}

fn lower_type(
    ty: &Type,
    bounds: Option<&BTreeMap<String, Vec<String>>>,
    types: &NameSet,
    traits: &NameSet,
) -> Base {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or("");
            if args.is_empty() {
                if let Some(type_bounds) = bounds.and_then(|bounds| bounds.get(name)) {
                    return Base::TypeVar {
                        name: name.to_string(),
                        bounds: type_bounds.clone(),
                    };
                }
            }
            let argument = |index| {
                args.get(index)
                    .map(|argument| lower_type(argument, bounds, types, traits))
                    .unwrap_or(Base::Any)
            };
            match name {
                "int" | "Int" | "ZZ" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32"
                | "u64" => Base::Int,
                "QQ" | "Rational" | "rational" => Base::Rational,
                "float" | "f8" | "f16" | "bf16" | "f32" | "f64" | "Real" => Base::Float,
                "str" => Base::Str,
                "bytes" => Base::Bytes,
                "bool" => Base::Bool,
                "list" => match args.first() {
                    Some(_) => match argument(0) {
                        Base::Trait(name) => Base::TraitList(name),
                        item => Base::ListOf(Box::new(item)),
                    },
                    None => Base::List,
                },
                "set" | "Set" | "FiniteSet" => match args.first() {
                    Some(_) => Base::SetOf(Box::new(argument(0))),
                    None => Base::FiniteSet,
                },
                "dict" => match args.as_slice() {
                    [_, _] => Base::DictOf(Box::new(argument(0)), Box::new(argument(1))),
                    _ => Base::Dict,
                },
                "tuple" => match args.is_empty() {
                    true => Base::Tuple,
                    false => Base::TupleOf(
                        args.iter()
                            .map(|argument| lower_type(argument, bounds, types, traits))
                            .collect(),
                    ),
                },
                "Tensor" | "DenseTensor" | "SparseTensor" | "tensor" => Base::Tensor {
                    element: Box::new(argument(0)),
                    rank: None,
                },
                "Option" if args.len() == 1 => Base::Option(Box::new(argument(0))),
                "Result" if args.len() == 2 => {
                    Base::Result(Box::new(argument(0)), Box::new(argument(1)))
                }
                "Signal" if args.len() == 1 => Base::Signal(Box::new(argument(0))),
                // Quantities carry their dimension (§5.55). The unit expression
                // only names dimensions, so `Quantity[nm]` is `Quantity[m]`;
                // bare `Quantity` is a quantity of unknown dimension; `duration`
                // is a time quantity. Like `int`, these are builtin names the
                // runtime's annotation check never lets a declaration shadow.
                "Quantity" | "quantity" => match args.as_slice() {
                    [] => Base::Quantity(None),
                    [unit] => quantity_annotation(unit),
                    _ => Base::Any,
                },
                "duration" => Base::Quantity(Some(units::TIME)),
                other if traits.contains(other) => Base::Trait(other.to_string()),
                other if types.contains(other) => Base::Named(other.to_string()),
                _ => Base::Any,
            }
        }
        TypeKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| lower_type(item, bounds, types, traits))
                .collect(),
        ),
        TypeKind::Union(items) => Base::union(
            items
                .iter()
                .map(|item| lower_type(item, bounds, types, traits)),
        ),
        TypeKind::Fn {
            params,
            ret,
            effects,
        } => Base::Function {
            params: params
                .iter()
                .map(|param| lower_type(param, bounds, types, traits))
                .collect(),
            ret: Box::new(lower_type(ret, bounds, types, traits)),
            // Function *types* compare rows by bare path: no canonicalization
            // and no scope arguments, because `StaticType` equality is
            // structural. `!{*}` still has to survive as the `*` entry.
            effects: match effects {
                EffectRow::Wildcard(_) => BTreeSet::from(["*".to_string()]),
                row => row
                    .effects()
                    .iter()
                    .map(|effect| effect.path.join("."))
                    .collect(),
            },
        },
        TypeKind::None => Base::None,
    }
}

/// The concrete type a value is *evidently* constructed as — a struct/enum
/// constructor whose type we know — else `None` (leave to runtime/other passes):
///   `Circle(r=1)` → `Circle`; `Severity.high` / `Escalation.page(...)` → the enum.
fn evident_named(e: &Expr, reg: &Registry) -> Option<String> {
    match &e.kind {
        // `T(...)` struct/enum constructor.
        ExprKind::Call { func, .. } => evident_named(func, reg),
        // `E.variant` (payload-less) or the callee `E.variant` of `E.variant(..)`.
        ExprKind::Attr { obj, .. } => match &obj.kind {
            ExprKind::Name(n) if reg.types.contains(n) => Some(n.clone()),
            _ => None,
        },
        ExprKind::Name(n) if reg.types.contains(n) => Some(n.clone()),
        _ => None,
    }
}

/// Conformance check for a value flowing into a trait-object slot. Sound: only a
/// value whose concrete type is *evident* and *known not to conform* is flagged.
fn check_slot(
    expression: &Expr,
    slot: &Base,
    reg: &Registry,
    where_: &str,
    out: &mut Vec<Finding>,
) {
    match slot {
        Base::Trait(trait_) => check_trait(expression, trait_, reg, where_, out),
        Base::TypeVar { bounds, .. } => {
            for trait_ in bounds.iter().filter(|bound| reg.traits.contains(*bound)) {
                check_trait(expression, trait_, reg, where_, out);
            }
        }
        Base::TraitList(trait_) => {
            if let ExprKind::List(items) = &expression.kind {
                for item in items {
                    check_trait(item, trait_, reg, where_, out);
                }
            }
        }
        Base::ListOf(item) => {
            if let ExprKind::List(items) = &expression.kind {
                for expression in items {
                    check_slot(expression, item, reg, where_, out);
                }
            }
        }
        Base::SetOf(item) => {
            if let ExprKind::Set(items) = &expression.kind {
                for expression in items {
                    check_slot(expression, item, reg, where_, out);
                }
            }
        }
        Base::TupleOf(slots) => {
            if let ExprKind::Tuple(items) = &expression.kind {
                for (expression, slot) in items.iter().zip(slots) {
                    check_slot(expression, slot, reg, where_, out);
                }
            }
        }
        Base::DictOf(key_slot, value_slot) => {
            if let ExprKind::Dict(entries) = &expression.kind {
                for (key, value) in entries {
                    check_slot(key, key_slot, reg, where_, out);
                    check_slot(value, value_slot, reg, where_, out);
                }
            }
        }
        Base::Option(slot) => {
            if let ExprKind::Call { func, args } = &expression.kind {
                if matches!(&func.kind, ExprKind::Name(name) if name == "Some") {
                    if let Some(value) = args.args.first() {
                        check_slot(value, slot, reg, where_, out);
                    }
                }
            }
        }
        Base::Result(ok, error) => {
            if let ExprKind::Call { func, args } = &expression.kind {
                let slot = match &func.kind {
                    ExprKind::Name(name) if name == "Ok" => ok,
                    ExprKind::Name(name) if name == "Err" => error,
                    _ => return,
                };
                if let Some(value) = args.args.first() {
                    check_slot(value, slot, reg, where_, out);
                }
            }
        }
        _ => {}
    }
}

fn check_trait(
    expression: &Expr,
    trait_: &str,
    reg: &Registry,
    where_: &str,
    out: &mut Vec<Finding>,
) {
    if let Some(ty) = evident_named(expression, reg) {
        if !reg.conforms(&ty, trait_) {
            out.push((
                expression.span,
                format!("`{ty}` does not conform to trait `{trait_}` required by {where_}"),
            ));
        }
    }
}

fn has_trait_constraints(ty: &Base) -> bool {
    match ty {
        Base::Trait(_) | Base::TraitList(_) => true,
        Base::TypeVar { bounds, .. } => !bounds.is_empty(),
        Base::ListOf(item) | Base::SetOf(item) | Base::Option(item) => has_trait_constraints(item),
        Base::DictOf(key, value) | Base::Result(key, value) => {
            has_trait_constraints(key) || has_trait_constraints(value)
        }
        Base::TupleOf(items) | Base::Union(items) => items.iter().any(has_trait_constraints),
        Base::Tensor { element, .. } => has_trait_constraints(element),
        Base::Function { params, ret, .. } => {
            params.iter().any(has_trait_constraints) || has_trait_constraints(ret)
        }
        _ => false,
    }
}

fn base_of_lit(l: &Lit) -> Base {
    match l {
        Lit::Int(_) | Lit::BigInt(_) => Base::Int,
        Lit::Float(_) => Base::Float,
        Lit::Quantity { unit, .. } => {
            units::literal_unit(unit).map_or(Base::Quantity(None), |(_, dims)| quantity_of(dims))
        }
        Lit::Str(_) => Base::Str,
        Lit::Bool(_) => Base::Bool,
        Lit::NoneLit => Base::None,
    }
}

// ----------------------------------------------------------------------------
// §5.55 static dimension checking
//
// A quantity's static type carries its dimension vector wherever the checker
// can establish it: literals (`2.5nm`), `Quantity(x, "unit")` with a literal
// unit, `physical_constant("k_B")`, `Quantity[...]` annotations, and the
// arithmetic over those. Every rule mirrors the runtime (`crate::domains`), a
// dimensionless result is a plain `float` exactly as the runtime collapses it,
// and an unknown dimension never produces a finding.
// ----------------------------------------------------------------------------

/// The static type of a value of these dimensions.
fn quantity_of(dims: units::Dims) -> Base {
    if dims == units::DIMENSIONLESS {
        Base::Float
    } else {
        Base::Quantity(Some(dims))
    }
}

/// `Quantity[<unit expr>]`: the parser stores the (validated) unit expression
/// as the argument's single path segment.
fn quantity_annotation(unit: &Type) -> Base {
    match &unit.kind {
        TypeKind::Named { path, args } if args.is_empty() && path.len() == 1 => {
            units::dims_of(&path[0]).map_or(Base::Quantity(None), quantity_of)
        }
        _ => Base::Quantity(None),
    }
}

/// `Some(dims)` for a type that is certainly a quantity (`dims` itself `None`
/// when unknown); `None` for anything else.
fn quantity_dims(ty: &Base) -> Option<Option<units::Dims>> {
    match ty {
        Base::Quantity(dims) => Some(*dims),
        _ => None,
    }
}

fn plain_number(ty: &Base) -> bool {
    matches!(ty, Base::Int | Base::Rational | Base::Float)
}

/// Whether a type mentions a quantity anywhere, so a typed import can only
/// ever add dimension facts, never retype an unrelated value.
fn mentions_quantity(ty: &Base) -> bool {
    match ty {
        Base::Quantity(_) => true,
        Base::ListOf(item)
        | Base::SetOf(item)
        | Base::Option(item)
        | Base::Signal(item)
        | Base::Tensor { element: item, .. } => mentions_quantity(item),
        Base::DictOf(key, value) | Base::Result(key, value) => {
            mentions_quantity(key) || mentions_quantity(value)
        }
        Base::TupleOf(items) | Base::Union(items) => items.iter().any(mentions_quantity),
        Base::Function { params, ret, .. } => {
            params.iter().any(mentions_quantity) || mentions_quantity(ret)
        }
        _ => false,
    }
}

fn string_literal(expression: &Expr) -> Option<&str> {
    match &expression.kind {
        ExprKind::Lit(Lit::Str(text)) => Some(text),
        _ => None,
    }
}

/// An `int`/`float` literal, through unary minus: the exponents `**` can be
/// judged against statically.
fn literal_number(expression: &Expr) -> Option<f64> {
    match &expression.kind {
        ExprKind::Lit(Lit::Int(value)) => Some(*value as f64),
        ExprKind::Lit(Lit::Float(value)) => Some(*value),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => literal_number(expr).map(|value| -value),
        _ => None,
    }
}

/// Why a static dimension computation has no result.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DimsFailure {
    /// An exponent would leave the integers (`1m ** 0.5`).
    NonIntegral,
    /// An exponent would exceed ±[`units::MAX_EXPONENT`] — the runtime's
    /// `ResourceLimit`.
    Range,
}

fn bounded_exponent(exponent: i16) -> Result<i16, DimsFailure> {
    if exponent.unsigned_abs() <= units::MAX_EXPONENT.unsigned_abs() {
        Ok(exponent)
    } else {
        Err(DimsFailure::Range)
    }
}

/// `dims * power` — the runtime's `quantity_root` rule for `**` and
/// `math.sqrt`.
fn scaled_dims(dims: units::Dims, power: f64) -> Result<units::Dims, DimsFailure> {
    let mut scaled = [0i16; 7];
    for (target, exponent) in scaled.iter_mut().zip(dims) {
        let exact = f64::from(exponent) * power;
        let rounded = exact.round();
        if (exact - rounded).abs() > 1e-9 {
            return Err(DimsFailure::NonIntegral);
        }
        if rounded.abs() > f64::from(units::MAX_EXPONENT) {
            return Err(DimsFailure::Range);
        }
        *target = rounded as i16;
    }
    Ok(scaled)
}

/// `left + sign * right` per exponent: the dimensions of a product (`sign` 1)
/// or quotient (`sign` -1).
fn combined_dims(
    left: units::Dims,
    right: units::Dims,
    sign: i16,
) -> Result<units::Dims, DimsFailure> {
    let mut combined = left;
    for (target, exponent) in combined.iter_mut().zip(right) {
        let sum = i32::from(*target) + i32::from(exponent) * i32::from(sign);
        *target = bounded_exponent(i16::try_from(sum).map_err(|_| DimsFailure::Range)?)?;
    }
    Ok(combined)
}

/// The static type of `left <op> right` when a quantity takes part, or `None`
/// to leave the pair to [`binary_type`].
///
/// A product or quotient involving an unknown dimension is `any`: it may cancel
/// to a plain `float` at runtime, so claiming "quantity" would be a guess.
fn quantity_binary_type(op: BinOp, left: &Base, right: &Base, exponent: &Expr) -> Option<Base> {
    let (left_dims, right_dims) = (quantity_dims(left), quantity_dims(right));
    if left_dims.is_none() && right_dims.is_none() {
        return None;
    }
    Some(match op {
        BinOp::Add | BinOp::Sub => match (left_dims, right_dims) {
            (Some(left), Some(right)) => Base::Quantity(left.or(right)),
            (Some(dims), None) if plain_number(right) => Base::Quantity(dims),
            (None, Some(dims)) if plain_number(left) => Base::Quantity(dims),
            _ => return None,
        },
        BinOp::Mul | BinOp::Div => {
            let sign = if op == BinOp::Mul { 1 } else { -1 };
            match (left_dims, right_dims) {
                (Some(Some(left)), Some(Some(right))) => {
                    combined_dims(left, right, sign).map_or(Base::Any, quantity_of)
                }
                (Some(_), Some(_)) => Base::Any,
                (Some(dims), None) if plain_number(right) => Base::Quantity(dims),
                (None, Some(dims)) if plain_number(left) => Base::Quantity(
                    dims.and_then(|dims| combined_dims(units::DIMENSIONLESS, dims, sign).ok()),
                ),
                _ => return None,
            }
        }
        BinOp::Pow => match left_dims? {
            Some(dims) => literal_number(exponent)
                .and_then(|power| scaled_dims(dims, power).ok())
                .map_or(Base::Any, quantity_of),
            None => Base::Any,
        },
        _ => return None,
    })
}

/// The `DimensionError` the runtime raises for `left <op> right`, reported
/// only when every dimension involved is statically known.
fn quantity_operand_error(op: BinOp, left: &Base, right: &Base, exponent: &Expr) -> Option<String> {
    let (left_dims, right_dims) = (quantity_dims(left), quantity_dims(right));
    let plain = |dims: units::Dims, verb: &str, preposition: &str| {
        format!(
            "cannot {verb} a plain number {preposition} {}; a number has no dimension (write `2 * 1s`, not `2 + 1s`, or compare magnitudes with `.value_in(\"s\")`)",
            units::describe_dims(dims)
        )
    };
    match op {
        BinOp::Add | BinOp::Sub => {
            let (verb, preposition) = if op == BinOp::Add {
                ("add", "to")
            } else {
                ("subtract", "from")
            };
            match (left_dims, right_dims) {
                (Some(Some(left)), Some(Some(right))) if left != right => {
                    Some(crate::domains::dimension_mismatch(verb, left, right))
                }
                (Some(Some(dims)), None) if plain_number(right) => {
                    Some(plain(dims, verb, preposition))
                }
                (None, Some(Some(dims))) if plain_number(left) => {
                    Some(plain(dims, verb, preposition))
                }
                _ => None,
            }
        }
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::Eq | BinOp::NotEq => {
            let plain = |dims| {
                format!(
                    "cannot compare {} with a plain number; compare against a quantity (`t < 2s`) or a converted magnitude (`t.value_in(\"s\") < 2`)",
                    units::describe_dims(dims)
                )
            };
            match (left_dims, right_dims) {
                (Some(Some(left)), Some(Some(right))) if left != right => {
                    Some(crate::domains::dimension_mismatch("compare", left, right))
                }
                (Some(Some(dims)), None) if plain_number(right) => Some(plain(dims)),
                (None, Some(Some(dims))) if plain_number(left) => Some(plain(dims)),
                _ => None,
            }
        }
        BinOp::Pow => {
            let (Some(Some(dims)), Some(power)) = (left_dims, literal_number(exponent)) else {
                return None;
            };
            match scaled_dims(dims, power) {
                Ok(_) => None,
                Err(DimsFailure::NonIntegral) => Some(format!(
                    "** {power} of {} leaves a non-integral dimension exponent",
                    units::describe_dims(dims)
                )),
                Err(DimsFailure::Range) => Some(exponent_range_error(&format!(
                    "** {power} of {}",
                    units::describe_dims(dims)
                ))),
            }
        }
        BinOp::Mul | BinOp::Div => {
            let sign = if op == BinOp::Mul { 1 } else { -1 };
            let (Some(Some(left)), Some(Some(right))) = (left_dims, right_dims) else {
                return None;
            };
            combined_dims(left, right, sign).err().map(|_| {
                exponent_range_error(&format!(
                    "{} {} {}",
                    units::describe_dims(left),
                    if op == BinOp::Mul { "*" } else { "/" },
                    units::describe_dims(right)
                ))
            })
        }
        _ => None,
    }
}

/// The runtime's `ResourceLimit` wording for a dimension exponent past the bound.
fn exponent_range_error(operation: &str) -> String {
    format!(
        "{operation} exceeds the dimension exponent bound ±{}",
        units::MAX_EXPONENT
    )
}

/// How a slot mismatch reads when a known dimension is at stake, mirroring the
/// runtime's annotation check: `(actual, expected)` wording, or `None` to keep
/// the ordinary type wording.
fn dimension_conflict(actual: &Base, expected: &Base) -> Option<(String, String)> {
    let Base::Quantity(Some(expected_dims)) = expected else {
        return None;
    };
    let actual = match actual {
        Base::Quantity(Some(dims)) if dims != expected_dims => units::describe_dims(*dims),
        Base::Int | Base::Rational | Base::Float => {
            format!("`{}`, which has no dimension", show(actual))
        }
        _ => return None,
    };
    Some((
        actual,
        format!(
            "`{}` — {}",
            show(expected),
            units::describe_dims(*expected_dims)
        ),
    ))
}

/// `Quantity(x, "unit")` and
/// `physical_constant("name")` with a literal string: builtins whose result
/// dimension the call spells out. `None` leaves the call to its registry row,
/// which answers a quantity of unknown dimension.
fn quantity_builtin_type(name: &str, args: &CallArgs) -> Option<Base> {
    match name {
        "Quantity" => {
            let unit = args.args.get(1).and_then(string_literal)?;
            units::dims_of(unit.trim()).ok().map(quantity_of)
        }
        "physical_constant" => {
            let name = args.args.first().and_then(string_literal)?;
            units::constant_named(name).map(|constant| quantity_of(constant.dims))
        }
        _ => None,
    }
}

/// `math.<name>` members the runtime evaluates only on a dimensionless
/// argument: a quantity with a dimension is a `DimensionError`.
const DIMENSIONLESS_MATH: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh",
    "exp", "exp2", "expm1", "ln", "log", "log2", "log10", "log1p", "erf", "erfc", "gamma",
    "lgamma",
];

/// The static type of a one-argument `math.<name>(q)` over a quantity, or
/// `None` to leave it to the registry row.
fn quantity_math_type(name: &str, args: &CallArgs, reg: &Registry, env: &TypeEnv) -> Option<Base> {
    let [argument] = args.args.as_slice() else {
        return None;
    };
    let dims = quantity_dims(&infer_expr(argument, reg, env))?;
    if name == "sqrt" {
        return Some(
            dims.and_then(|dims| scaled_dims(dims, 0.5).ok())
                .map_or(Base::Any, quantity_of),
        );
    }
    Some(if DIMENSIONLESS_MATH.contains(&name) {
        Base::Float
    } else {
        Base::Any
    })
}

fn check_quantity_math_call(
    name: &str,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    if crate::prelude::math_rejects_quantity(name, args.args.len()) {
        let quantity = args.args.iter().find_map(|argument| {
            match quantity_dims(&infer_expr(argument, reg, env)) {
                Some(Some(dims)) => Some((argument.span, dims)),
                _ => None,
            }
        });
        if let Some((span, dims)) = quantity {
            out.push((
                span,
                format!(
                    "math.{name} requires a dimensionless argument, got {}; divide by a reference quantity first (`math.{name}(x / 1nm)`)",
                    units::describe_dims(dims)
                ),
            ));
        }
        return;
    }
    let [argument] = args.args.as_slice() else {
        return;
    };
    let Some(Some(dims)) = quantity_dims(&infer_expr(argument, reg, env)) else {
        return;
    };
    if name == "sqrt" && scaled_dims(dims, 0.5).is_err() {
        out.push((
            argument.span,
            format!(
                "math.sqrt of {} leaves a non-integral dimension exponent",
                units::describe_dims(dims)
            ),
        ));
    } else if DIMENSIONLESS_MATH.contains(&name) {
        out.push((
            argument.span,
            format!(
                "math.{name} requires a dimensionless argument, got {}; divide by a reference quantity first (`math.{name}(x / 1nm)`)",
                units::describe_dims(dims)
            ),
        ));
    }
}

/// The static type of `q.<method>(...)` on a quantity receiver, or `None` for
/// a method this rule does not type.
fn quantity_method_type(
    receiver: Option<units::Dims>,
    method: &str,
    args: &CallArgs,
) -> Option<Base> {
    match method {
        // The result keeps the receiver's dimension, which the unit names when
        // the receiver's is unknown (any other unit is a runtime error).
        "to" => Some(match receiver {
            Some(dims) => Base::Quantity(Some(dims)),
            None => args
                .args
                .first()
                .and_then(string_literal)
                .and_then(|unit| units::dims_of(unit).ok())
                .map_or(Base::Quantity(None), quantity_of),
        }),
        "value_in" | "to_celsius" => Some(Base::Float),
        _ => None,
    }
}

/// Conversion findings for `q.to("u")`, `q.value_in("u")`, `q.to_celsius()`.
/// A unit spelling the table does not resolve is left to the runtime.
fn check_quantity_method(
    span: sema_core::span::Span,
    receiver: units::Dims,
    method: &str,
    args: &CallArgs,
    out: &mut Vec<Finding>,
) {
    match method {
        "to" | "value_in" => {
            let Some(unit) = args.args.first() else {
                return;
            };
            let Some(Ok(target)) = string_literal(unit).map(units::dims_of) else {
                return;
            };
            if target != receiver {
                out.push((
                    unit.span,
                    crate::domains::dimension_mismatch("convert", receiver, target),
                ));
            }
        }
        "to_celsius" if receiver != units::TEMPERATURE => out.push((
            span,
            format!(
                "to_celsius needs a temperature (K), got {}",
                units::describe_dims(receiver)
            ),
        )),
        _ => {}
    }
}

fn operator_fn(span: sema_core::span::Span, operator: &OperatorDecl) -> FnDef {
    FnDef {
        span,
        decorators: Vec::new(),
        type_params: Vec::new(),
        pub_: false,
        simulate: operator.simulate,
        stream: false,
        mut_: false,
        name: format!("operator{}", operator.op),
        params: operator.params.clone(),
        ret: operator.ret.clone(),
        effects: operator.effects.clone(),
        by: operator.by.clone(),
        from: None,
        body: operator.body.clone(),
        sig_only: false,
    }
}

fn check_decl(decl: &Decl, reg: &Registry, env: &mut TypeEnv, out: &mut Vec<Finding>) {
    match &decl.kind {
        DeclKind::Def(function) => {
            if function.simulate || function.from.is_some() || function.sig_only {
                return;
            }
            if let Err(error) = crate::decorator::inject_targets(function) {
                out.push((function.span, error));
            }
            let ret = reg.function(&function.name).map(|signature| &signature.ret);
            check_fn_body(function, &function.body, reg, ret, env, out);
        }
        DeclKind::Operator(operator) => {
            if operator.simulate || operator.by.is_some() {
                return;
            }
            let function = operator_fn(decl.span, operator);
            let ret = operator
                .ret
                .as_ref()
                .map(|ty| base_of(ty, &reg.types, &reg.traits));
            check_fn_body(&function, &operator.body, reg, ret.as_ref(), env, out);
        }
        DeclKind::Circuit(circuit) => {
            let ret = reg
                .function(&circuit.callable.name)
                .map(|signature| &signature.ret);
            check_fn_body(
                &circuit.callable,
                &circuit.callable.body,
                reg,
                ret,
                env,
                out,
            );
        }
        DeclKind::Struct(structure) => {
            check_block(&structure.items, reg, None, &mut env.clone(), out)
        }
        DeclKind::Enum(enumeration) => {
            check_block(&enumeration.items, reg, None, &mut env.clone(), out)
        }
        DeclKind::Impl(implementation) => {
            if let Err(error) = crate::service::validate_service_implementation(
                implementation,
                &reg.service_infos,
                &reg.wire_catalog,
            ) {
                out.push((
                    decl.span,
                    format!("invalid service implementation: {error}"),
                ));
            }
            check_impl_items(implementation, reg, &mut env.clone(), out)
        }
        DeclKind::Trait(trait_) => check_block(&trait_.body, reg, None, &mut env.clone(), out),
        DeclKind::Suite(service) if service.kw == SuiteKind::Service => {
            if let Err(error) = crate::service::build_service_info(service, &reg.wire_catalog) {
                out.push((decl.span, format!("invalid service declaration: {error}")));
            }
        }
        DeclKind::Suite(suite) if suite.kw == SuiteKind::Component => {
            let mut method_env = env.clone();
            method_env.set("self", Base::Named(suite.name.clone()));
            method_env.method_receiver = Some(Base::Named(suite.name.clone()));
            if let Some(fields) = reg.suite_fields.get(&suite.name) {
                for field in fields {
                    method_env.set(&field.name, field.ty.clone());
                }
            }
            for statement in &suite.body {
                if let StmtKind::Def(method) = &statement.kind {
                    if method.simulate || method.from.is_some() || method.sig_only {
                        continue;
                    }
                    let ret = reg
                        .methods
                        .get(&suite.name)
                        .and_then(|methods| methods.get(&method.name))
                        .map(|signature| &signature.ret);
                    check_fn_body(method, &method.body, reg, ret, &method_env, out);
                }
            }
        }
        DeclKind::Equation(equation) => check_equation(equation, reg, out),
        DeclKind::Stmt(statement) => check_stmt(statement, reg, None, env, out),
        _ => {}
    }
}

/// Walk an `impl` body, letting a method that omits `-> T` inherit the return
/// type its trait declares (§3.9).
///
/// The trait signature is the authority on the contract, so restating it on
/// every implementation is the same restatement `-> T` is on a private helper
/// — with the added hazard that the two spellings can drift. Inheriting is
/// therefore allowed, and the inherited type is *checked*: the body must
/// satisfy the contract it is implementing.
///
/// A method that declares its own return type keeps today's behaviour
/// (unchecked here). Reconciling a declared impl signature against its trait is
/// a conformance rule that does not exist yet in `check.rs`, which reads trait
/// returns only for law validation; adding it is a separate change, not a side
/// effect of this one.
fn check_impl_items(
    implementation: &ImplDecl,
    reg: &Registry,
    env: &mut TypeEnv,
    out: &mut Vec<Finding>,
) {
    for item in &implementation.items {
        let inherited = match (&item.kind, &implementation.trait_name) {
            (StmtKind::Def(method), Some(trait_)) if method.ret.is_none() => reg
                .trait_returns
                .get(&(trait_.clone(), method.name.clone())),
            _ => None,
        };
        let (Some(ret), StmtKind::Def(method)) = (inherited, &item.kind) else {
            check_stmt(item, reg, None, env, out);
            continue;
        };
        if !(method.simulate || method.from.is_some() || method.sig_only) {
            check_fn_body(method, &method.body, reg, Some(ret), env, out);
        }
    }
}

/// Walk a function body in an isolated environment seeded from module globals
/// and parameters. Native namespace checks are suppressed only when that
/// namespace is rebound by this function.
fn check_fn_body(
    function: &FnDef,
    body: &Block,
    reg: &Registry,
    ret: Option<&Base>,
    parent_env: &TypeEnv,
    out: &mut Vec<Finding>,
) {
    let math_active = reg.native_math.get();
    let lean_active = reg.native_lean.get();
    let smt_active = reg.native_smt.get();
    let cas_active = reg.native_cas.get();
    let latex_active = reg.native_latex.get();
    let python_active = reg.native_python.get();
    if math_active && fn_binds_name(function, "math") {
        reg.native_math.set(false);
    }
    if lean_active && fn_binds_name(function, "lean") {
        reg.native_lean.set(false);
    }
    if smt_active && fn_binds_name(function, "smt") {
        reg.native_smt.set(false);
    }
    if cas_active && fn_binds_name(function, "cas") {
        reg.native_cas.set(false);
    }
    if latex_active && fn_binds_name(function, "latex") {
        reg.native_latex.set(false);
    }
    if python_active && fn_binds_name(function, "python") {
        reg.native_python.set(false);
    }

    let bounds = function
        .type_params
        .iter()
        .map(|parameter| (parameter.name.clone(), parameter.bounds.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut env = parent_env.clone();
    let receiver = env.method_receiver.take();
    // A nested `def` is its own inference node: its calls are demand of the
    // nested body, not of the function that merely defines it.
    if let Some(recorder) = &mut env.recorder {
        recorder.node = recorder.nodes.get(&function.span.start).copied();
    }
    // An omitted row is no longer invisible: the row inference derived for this
    // body is enforced in its place, so every call inside it is checked. Still
    // `None` when inference could not determine the row, because there is then
    // no set to police against (§3.6, `crate::effect_infer`).
    env.allowed_effects = canonical_row(&function.effects).or_else(|| {
        reg.inferred_rows
            .borrow()
            .get(&function.span.start)
            .cloned()
    });
    for (index, parameter) in function.params.iter().enumerate() {
        if index == 0 && parameter.name == "self" {
            if let Some(receiver) = &receiver {
                env.set("self", receiver.clone());
                continue;
            }
        }
        if let Some(default) = &parameter.default {
            let previous = env.recorder.as_ref().and_then(|recorder| recorder.node);
            if let Some(recorder) = &mut env.recorder {
                recorder.node = recorder.nodes.get(&default.span.start).copied();
            }
            check_expr(default, reg, &env, out);
            if let Some(recorder) = &mut env.recorder {
                recorder.node = previous;
            }
        }
        let ty = parameter
            .ty
            .as_ref()
            .map(|ty| param_base(ty, &bounds, &reg.types, &reg.traits))
            .unwrap_or(Base::Any);
        env.set(parameter.name.clone(), ty);
    }
    check_block(body, reg, ret, &mut env, out);
    reg.native_math.set(math_active);
    reg.native_lean.set(lean_active);
    reg.native_smt.set(smt_active);
    reg.native_cas.set(cas_active);
    reg.native_latex.set(latex_active);
    reg.native_python.set(python_active);
}

fn check_block(
    block: &Block,
    reg: &Registry,
    ret: Option<&Base>,
    env: &mut TypeEnv,
    out: &mut Vec<Finding>,
) {
    for statement in block {
        check_stmt(statement, reg, ret, env, out);
    }
}

fn tensor_list_item_conflicts(element: &Base, rank: usize, expected: &Base) -> bool {
    if rank == 1 {
        return element.conflicts_with(expected);
    }
    match expected {
        Base::List => false,
        Base::ListOf(item) => tensor_list_item_conflicts(element, rank - 1, item),
        _ => true,
    }
}

fn annotation_conflicts(actual: &Base, expected: &Base) -> bool {
    match (actual, expected) {
        (Base::Union(actual), expected) => actual
            .iter()
            .any(|actual| annotation_conflicts(actual, expected)),
        (Base::Tensor { rank, .. }, Base::List) => rank == &Some(0),
        (Base::Tensor { element, rank }, Base::ListOf(item)) => match rank {
            None => false,
            Some(0) => true,
            Some(rank) => tensor_list_item_conflicts(element, *rank, item),
        },
        _ => actual.conflicts_with(expected),
    }
}

fn check_stmt(
    statement: &Stmt,
    reg: &Registry,
    ret: Option<&Base>,
    env: &mut TypeEnv,
    out: &mut Vec<Finding>,
) {
    match &statement.kind {
        StmtKind::Expr(expression) => check_expr(expression, reg, env, out),
        StmtKind::Assign {
            target, ty, value, ..
        } => {
            check_expr(value, reg, env, out);
            let native = capture_native_value(value, env, reg);
            let bound_method = known_bound_method(value, env, reg)
                .map(|(owner, method, _)| (owner.to_string(), method.to_string()));
            let erased_bound = matches!(&value.kind, ExprKind::Name(name) if env.erased_bound_methods.contains(name));
            let actual = infer_expr(value, reg, env);
            let binding = match ty {
                Some(annotation) => {
                    let expected = base_of(annotation, &reg.types, &reg.traits);
                    if has_trait_constraints(&expected) {
                        check_slot(value, &expected, reg, "the binding's type", out);
                    } else if annotation_conflicts(&actual, &expected) {
                        let message = match dimension_conflict(&actual, &expected) {
                            Some((actual, expected)) => {
                                format!("binding expects {expected}, got {actual}")
                            }
                            None => format!(
                                "binding expects `{}`, got `{}`",
                                show(&expected),
                                show(&actual)
                            ),
                        };
                        out.push((value.span, message));
                    }
                    expected
                }
                None => actual,
            };
            if let AssignTarget::Pattern(pattern) = target {
                validate_pattern(pattern, &binding, reg, out);
                if !pattern_is_irrefutable(pattern, &binding, reg) {
                    out.push((
                        pattern.span,
                        "destructuring assignment requires an irrefutable pattern; use `match` for conditional patterns".into(),
                    ));
                }
            }
            bind_assign_target(target, binding, reg, env);
            if let (AssignTarget::Name(name), Some(native)) = (target, native) {
                env.native_values.insert(name.clone(), native);
            }
            if let (AssignTarget::Name(name), Some(method)) = (target, bound_method) {
                env.bound_methods.insert(name.clone(), method);
            }
            if let AssignTarget::Name(name) = target {
                if erased_bound {
                    env.erased_bound_methods.insert(name.clone());
                }
            }
        }
        StmtKind::Return(value) => {
            let actual = match value {
                Some(expression) => {
                    check_expr(expression, reg, env, out);
                    infer_expr(expression, reg, env)
                }
                None => Base::None,
            };
            // Return-type inference drives this same walk (see
            // `infer_def_return`) to reuse its local/branch threading, and
            // reads the body's exits back out here.
            if let Some(sites) = reg.return_sites.borrow_mut().as_mut() {
                match value {
                    Some(expression) => sites.push((expression.span, Some(actual.clone()))),
                    None => sites.push((statement.span, None)),
                }
            }
            if let Some(expected) = ret {
                if let Some(expression) = value {
                    if has_trait_constraints(expected) {
                        check_slot(expression, expected, reg, "the return type", out);
                    } else if annotation_conflicts(&actual, expected) {
                        let message = match dimension_conflict(&actual, expected) {
                            Some((actual, expected)) => format!(
                                "returns {actual} but the function's return type is {expected}"
                            ),
                            None => format!(
                                "returns `{}` but the function's return type is `{}`",
                                show(&actual),
                                show(expected)
                            ),
                        };
                        out.push((expression.span, message));
                    }
                } else if annotation_conflicts(&actual, expected) {
                    out.push((
                        statement.span,
                        format!(
                            "returns `None` but the function's return type is `{}`",
                            show(expected)
                        ),
                    ));
                }
            }
        }
        StmtKind::Yield(expression) => check_expr(expression, reg, env, out),
        StmtKind::If { arms, else_ } => {
            let mut branches = Vec::new();
            for (condition, body) in arms {
                check_expr(condition, reg, env, out);
                let mut branch = env.clone();
                check_block(body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            if let Some(body) = else_ {
                let mut branch = env.clone();
                check_block(body, reg, ret, &mut branch, out);
                branches.push(branch);
            } else {
                branches.push(env.clone());
            }
            merge_branch_envs(env, &branches);
        }
        StmtKind::While { cond, body } => {
            check_expr(cond, reg, env, out);
            let mut branch = env.clone();
            check_block(body, reg, ret, &mut branch, out);
            merge_loop_env(env, &branch);
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            let mut branch = env.clone();
            check_block(body, reg, ret, &mut branch, out);
            check_expr(cond, reg, &branch, out);
            if let Some(max_iters) = max_iters {
                check_expr(max_iters, reg, env, out);
                let actual = infer_expr(max_iters, reg, env);
                if actual.conflicts_with(&Base::Int) {
                    out.push((
                        max_iters.span,
                        format!("`max_iters` expects `int`, got `{}`", show(&actual)),
                    ));
                }
            }
            *env = branch;
        }
        StmtKind::For {
            pattern,
            iter,
            body,
        } => {
            check_expr(iter, reg, env, out);
            let item_type = iterable_item(infer_expr(iter, reg, env));
            validate_pattern(pattern, &item_type, reg, out);
            if !pattern_is_irrefutable(pattern, &item_type, reg) {
                out.push((
                    pattern.span,
                    "`for` requires an irrefutable binding pattern".into(),
                ));
            }
            let mut branch = env.clone();
            bind_pattern(pattern, item_type, reg, &mut branch);
            check_block(body, reg, ret, &mut branch, out);
            merge_loop_env(env, &branch);
        }
        StmtKind::Match { scrutinee, arms } => {
            check_expr(scrutinee, reg, env, out);
            let scrutinee_type = infer_expr(scrutinee, reg, env);
            let mut branches = Vec::new();
            for arm in arms {
                let mut branch = env.clone();
                validate_pattern(&arm.pattern, &scrutinee_type, reg, out);
                bind_pattern(&arm.pattern, scrutinee_type.clone(), reg, &mut branch);
                if let Some(guard) = &arm.guard {
                    check_expr(guard, reg, &branch, out);
                }
                check_block(&arm.body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            check_match_exhaustiveness(statement.span, &scrutinee_type, arms, reg, out);
            if !branches.is_empty() {
                merge_branch_envs(env, &branches);
            }
        }
        StmtKind::With { head, body } => {
            let mut branch = env.clone();
            match head {
                WithHead::Policy(value) => check_expr(value, reg, env, out),
                WithHead::Bind { name, value } => {
                    check_expr(value, reg, env, out);
                    branch.set(name.join("."), infer_expr(value, reg, env));
                }
                WithHead::Expr { value, as_ } => {
                    check_expr(value, reg, env, out);
                    let intrinsic = matches!(&value.kind, ExprKind::Name(name) if name == "meter")
                        || matches!(&value.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(name) if name == "budget" || name == "pipeline"));
                    if !intrinsic {
                        match infer_expr(value, reg, env) {
                            Base::Named(name) if reg.structs.contains_key(&name) || reg.methods.contains_key(&name) => {
                                match reg.methods.get(&name).and_then(|methods| methods.get("release")) {
                                    Some(method) if method.effects.is_some() && (method.params.is_empty()
                                        || matches!(method.params.as_slice(), [(name, _, _, _)] if name == "self")) => {
                                        check_required_effects(value.span, &format!("{name}.release"),
                                            &crate::effect_demand::required_effects(&crate::effect_demand::Callee::user_fn(method.effects.as_ref(), method.foreign)),
                                            env, out);
                                    }
                                    _ => out.push((value.span, "with resource requires Scoped.release() with an explicit effect row".to_string())),
                                }
                            }
                            Base::Any | Base::Named(_) => {}
                            _ => out.push((value.span, "with resource requires Scoped.release() with an explicit effect row".to_string())),
                        }
                    }
                    if let ExprKind::Name(container_name) = &value.kind {
                        if let Some(local_services) =
                            reg.container_local_services.get(container_name)
                        {
                            branch.local_services = local_services.clone();
                        }
                    }
                    if let Some(name) = as_ {
                        branch.set(name.clone(), infer_expr(value, reg, env));
                    }
                }
            }
            check_block(body, reg, ret, &mut branch, out);
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            let mut branches = Vec::new();
            let mut success = env.clone();
            match head {
                ExpectHead::Bind { name, value } => {
                    check_expr(value, reg, env, out);
                    let success_type = match infer_expr(value, reg, env) {
                        Base::Result(value, _) => *value,
                        value => value,
                    };
                    success.set(name.clone(), success_type);
                }
                ExpectHead::Expr(value) => check_expr(value, reg, env, out),
            }
            check_block(body, reg, ret, &mut success, out);
            branches.push(success);
            for arm in excepts {
                let mut branch = env.clone();
                if let Some(name) = &arm.as_ {
                    branch.set(name.clone(), Base::Named(arm.error.join(".")));
                }
                check_block(&arm.body, reg, ret, &mut branch, out);
                branches.push(branch);
            }
            merge_branch_envs(env, &branches);
        }
        StmtKind::Emit { args, .. } => {
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
        }
        StmtKind::Require(expression)
        | StmtKind::Ensure(expression)
        | StmtKind::Invariant(expression)
        | StmtKind::Check(expression) => check_expr(expression, reg, env, out),
        StmtKind::Breakpoint {
            when: Some(expression),
        } => check_expr(expression, reg, env, out),
        StmtKind::Def(function) => {
            if !(function.simulate || function.from.is_some() || function.sig_only) {
                // A nested `def` is its own function: its returns belong to it,
                // not to whatever body inference is currently unifying.
                let outer = reg.return_sites.borrow_mut().take();
                check_fn_body(function, &function.body, reg, None, env, out);
                *reg.return_sites.borrow_mut() = outer;
            }
        }
        StmtKind::EquationBlock(items) => check_equation_items(items, out),
        StmtKind::Directive {
            name,
            args,
            kwargs,
            body,
            ..
        } => {
            if *name == Directive::Use
                && matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(kind)) if kind == "tools")
            {
                if let Some(Expr {
                    kind: ExprKind::List(tools),
                    ..
                }) = args.get(1)
                {
                    for tool in tools {
                        let Some(name) = callable_name(tool, env) else {
                            check_required_effects(
                                tool.span,
                                "<agent tool>",
                                &crate::effect_demand::EffectDemand::Unknown(
                                    crate::effect_demand::UnknownReason::DynamicDispatch,
                                ),
                                env,
                                out,
                            );
                            continue;
                        };
                        let imported = reg.imported_fns.borrow();
                        let signature = if env.locals.contains_key(name.as_ref()) {
                            None
                        } else {
                            imported
                                .get(name.as_ref())
                                .or_else(|| reg.function(name.as_ref()))
                        };
                        let demand = match signature {
                            Some(signature) => crate::effect_demand::required_effects(
                                &crate::effect_demand::Callee::user_fn(
                                    signature.effects.as_ref(),
                                    signature.foreign,
                                ),
                            ),
                            None => match infer_expr(tool, reg, env) {
                                Base::Function { effects, .. } => {
                                    crate::effect_demand::required_effects(
                                        &crate::effect_demand::Callee::function_value(&effects),
                                    )
                                }
                                _ => crate::effect_demand::EffectDemand::Unknown(
                                    crate::effect_demand::UnknownReason::DynamicDispatch,
                                ),
                            },
                        };
                        check_required_effects(tool.span, name.as_ref(), &demand, env, out);
                    }
                }
            }
            for argument in args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in kwargs {
                check_expr(argument, reg, env, out);
            }
            if let Some(body) = body {
                check_block(body, reg, ret, &mut env.clone(), out);
            }
        }
        _ => {}
    }
}

fn bind_assign_target(target: &AssignTarget, ty: Base, reg: &Registry, env: &mut TypeEnv) {
    match target {
        AssignTarget::Name(name) => env.set(name.clone(), ty),
        AssignTarget::Pattern(pattern) => bind_pattern(pattern, ty, reg, env),
        AssignTarget::Expr(_) => {}
    }
}

fn bind_pattern(pattern: &Pattern, ty: Base, reg: &Registry, env: &mut TypeEnv) {
    match &pattern.kind {
        PatternKind::Bind(name) => env.set(name.clone(), ty),
        PatternKind::Tuple(patterns) => {
            let members = match ty {
                Base::TupleOf(members) if members.len() == patterns.len() => members,
                other => vec![iterable_item(other); patterns.len()],
            };
            for (pattern, member) in patterns.iter().zip(members) {
                bind_pattern(pattern, member, reg, env);
            }
        }
        PatternKind::Ctor { path, args, fields } => {
            let variant = path.last().map(String::as_str).unwrap_or_default();
            let payloads = match (&ty, variant) {
                (Base::Option(item), "Some") => {
                    vec![("value".into(), (**item).clone(), false, ParamKind::Normal)]
                }
                (Base::Result(ok, _), "Ok") => {
                    vec![("value".into(), (**ok).clone(), false, ParamKind::Normal)]
                }
                (Base::Result(_, error), "Err") => {
                    vec![("error".into(), (**error).clone(), false, ParamKind::Normal)]
                }
                (Base::Named(type_name), _) => reg
                    .enum_payloads
                    .get(&(type_name.clone(), variant.to_string()))
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            for (index, argument) in args.iter().enumerate() {
                bind_pattern(
                    argument,
                    payloads
                        .get(index)
                        .map(|(_, ty, _, _)| ty.clone())
                        .unwrap_or(Base::Any),
                    reg,
                    env,
                );
            }

            let structure = match &ty {
                Base::Named(type_name) if reg.structs.contains_key(type_name) => {
                    Some(type_name.as_str())
                }
                _ => path
                    .last()
                    .map(String::as_str)
                    .filter(|type_name| reg.structs.contains_key(*type_name)),
            };
            for (name, field) in fields {
                let field_type = payloads
                    .iter()
                    .find(|(parameter, _, _, _)| parameter == name)
                    .map(|(_, ty, _, _)| ty.clone())
                    .or_else(|| {
                        structure
                            .and_then(|type_name| reg.structs.get(type_name))
                            .and_then(|declared| declared.iter().find(|item| item.name == *name))
                            .map(|item| item.ty.clone())
                    })
                    .unwrap_or(Base::Any);
                bind_pattern(field, field_type, reg, env);
            }
        }
        PatternKind::Or(patterns) => {
            let mut branches = Vec::new();
            for pattern in patterns {
                let mut branch = env.clone();
                bind_pattern(pattern, ty.clone(), reg, &mut branch);
                branches.push(branch);
            }
            if !branches.is_empty() {
                merge_branch_envs(env, &branches);
            }
        }
        PatternKind::Regex(pattern) => {
            if let Ok(regex) = crate::rex::compile(pattern) {
                for (name, conversion) in regex.capture_types() {
                    env.set(
                        name,
                        match conversion {
                            crate::rex::Conv::Str => Base::Str,
                            crate::rex::Conv::Int => Base::Int,
                        },
                    );
                }
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) => {}
    }
}

fn constructor_members(
    ty: &Base,
    path: &[String],
    reg: &Registry,
) -> Result<Option<(bool, Vec<(String, Base)>)>, String> {
    let variant = path.last().map(String::as_str).unwrap_or_default();
    let parent_matches = |name: &str| path.len() == 1 || path[path.len() - 2] == name;
    match ty {
        Base::Any | Base::Union(_) => Ok(None),
        Base::Option(item) if variant == "Some" && parent_matches("Option") => {
            Ok(Some((false, vec![("value".into(), (**item).clone())])))
        }
        Base::Result(ok, _) if variant == "Ok" && parent_matches("Result") => {
            Ok(Some((false, vec![("value".into(), (**ok).clone())])))
        }
        Base::Result(_, error) if variant == "Err" && parent_matches("Result") => {
            Ok(Some((false, vec![("error".into(), (**error).clone())])))
        }
        Base::Named(type_name) if reg.structs.contains_key(type_name) && variant == type_name => {
            Ok(Some((
                true,
                reg.structs[type_name]
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect(),
            )))
        }
        Base::Named(type_name)
            if reg
                .enums
                .get(type_name)
                .is_some_and(|variants| variants.contains(variant))
                && parent_matches(type_name) =>
        {
            Ok(Some((
                false,
                reg.enum_payloads
                    .get(&(type_name.clone(), variant.into()))
                    .into_iter()
                    .flatten()
                    .map(|(name, ty, _, _)| (name.clone(), ty.clone()))
                    .collect(),
            )))
        }
        _ => Err(format!(
            "constructor pattern `{}` cannot match `{}`",
            path.join("."),
            show(ty)
        )),
    }
}

fn validate_pattern(pattern: &Pattern, ty: &Base, reg: &Registry, out: &mut Vec<Finding>) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => {}
        PatternKind::Literal(literal) => {
            let actual = base_of_lit(literal);
            if actual.conflicts_with(ty) {
                out.push((
                    pattern.span,
                    format!("pattern `{}` cannot match `{}`", show(&actual), show(ty)),
                ));
            }
        }
        PatternKind::Regex(source) => {
            if ty.conflicts_with(&Base::Str) {
                out.push((
                    pattern.span,
                    format!("regex pattern requires `str`, got `{}`", show(ty)),
                ));
            }
            match crate::rex::compile(source) {
                Ok(regex) => {
                    let mut captures = BTreeSet::new();
                    for (name, _) in regex.capture_types() {
                        if !captures.insert(name.clone()) {
                            out.push((
                                pattern.span,
                                format!("regex pattern binds capture `{name}` more than once"),
                            ));
                        }
                    }
                }
                Err(error) => out.push((pattern.span, format!("invalid regex pattern: {error}"))),
            }
        }
        PatternKind::Tuple(patterns) => {
            let members = match ty {
                Base::TupleOf(members) if members.len() == patterns.len() => members.clone(),
                Base::TupleOf(members) => {
                    out.push((
                        pattern.span,
                        format!(
                            "tuple pattern expects {} values, got {}",
                            patterns.len(),
                            members.len()
                        ),
                    ));
                    return;
                }
                Base::ListOf(item) => vec![(**item).clone(); patterns.len()],
                Base::Any | Base::Tuple | Base::List | Base::Union(_) => {
                    vec![Base::Any; patterns.len()]
                }
                other => {
                    out.push((
                        pattern.span,
                        format!("tuple pattern cannot match `{}`", show(other)),
                    ));
                    return;
                }
            };
            for (pattern, member) in patterns.iter().zip(&members) {
                validate_pattern(pattern, member, reg, out);
            }
        }
        PatternKind::Ctor { path, args, fields } => {
            let members = match constructor_members(ty, path, reg) {
                Ok(Some((structure, members))) => {
                    if structure && !args.is_empty() {
                        out.push((
                            pattern.span,
                            "struct patterns require named fields; positional fields are not allowed".into(),
                        ));
                    }
                    members
                }
                Ok(None) => return,
                Err(error) => {
                    out.push((pattern.span, error));
                    return;
                }
            };
            if args.len() > members.len() {
                out.push((
                    pattern.span,
                    format!(
                        "constructor pattern has {} positional fields, but only {} exist",
                        args.len(),
                        members.len()
                    ),
                ));
            }
            for (argument, (_, member)) in args.iter().zip(&members) {
                validate_pattern(argument, member, reg, out);
            }
            let mut claimed = members
                .iter()
                .take(args.len())
                .map(|(name, _)| name.clone())
                .collect::<BTreeSet<_>>();
            for (name, field) in fields {
                let Some((_, member)) = members.iter().find(|(member, _)| member == name) else {
                    out.push((
                        field.span,
                        format!("constructor pattern has no field `{name}`"),
                    ));
                    continue;
                };
                if !claimed.insert(name.clone()) {
                    out.push((
                        field.span,
                        format!("constructor pattern binds field `{name}` more than once"),
                    ));
                    continue;
                }
                validate_pattern(field, member, reg, out);
            }
        }
        PatternKind::Or(patterns) => {
            let mut expected = None;
            for alternative in patterns {
                validate_pattern(alternative, ty, reg, out);
                let mut bindings = TypeEnv::default();
                bind_pattern(alternative, ty.clone(), reg, &mut bindings);
                if expected
                    .as_ref()
                    .is_some_and(|expected| expected != &bindings.locals)
                {
                    out.push((
                        alternative.span,
                        "or-pattern alternatives must bind the same names at the same types".into(),
                    ));
                } else if expected.is_none() {
                    expected = Some(bindings.locals);
                }
            }
        }
    }
}

fn pattern_is_irrefutable(pattern: &Pattern, ty: &Base, reg: &Registry) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => true,
        PatternKind::Tuple(patterns) => match ty {
            Base::TupleOf(members) if patterns.len() == members.len() => patterns
                .iter()
                .zip(members)
                .all(|(pattern, member)| pattern_is_irrefutable(pattern, member, reg)),
            _ => false,
        },
        PatternKind::Ctor { path, args, fields } if args.is_empty() => {
            let Ok(Some((true, members))) = constructor_members(ty, path, reg) else {
                return false;
            };
            let mut seen = BTreeSet::new();
            fields.iter().all(|(name, pattern)| {
                seen.insert(name)
                    && members
                        .iter()
                        .find(|(member, _)| member == name)
                        .is_some_and(|(_, member)| pattern_is_irrefutable(pattern, member, reg))
            })
        }
        PatternKind::Literal(_)
        | PatternKind::Regex(_)
        | PatternKind::Ctor { .. }
        | PatternKind::Or(_) => false,
    }
}

fn iterable_item(ty: Base) -> Base {
    match ty {
        Base::ListOf(item) | Base::SetOf(item) | Base::Option(item) => *item,
        Base::DictOf(key, _) => *key,
        Base::TupleOf(items) => Base::union(items),
        Base::Tensor { element, rank } => Base::Tensor {
            element,
            rank: rank.map(|rank| rank.saturating_sub(1)),
        },
        Base::Str => Base::Str,
        Base::Bytes => Base::Int,
        _ => Base::Any,
    }
}

fn merge_branch_envs(env: &mut TypeEnv, branches: &[TypeEnv]) {
    let Some(first) = branches.first() else {
        return;
    };
    let mut merged = first.locals.clone();
    for branch in &branches[1..] {
        for (name, ty) in &mut merged {
            *ty = Base::join(ty.clone(), branch.get(name));
        }
        for name in branch.locals.keys() {
            // A binding on any path shadows the ambient name. Missing paths
            // make its type unknown, not a resurrected prelude callable.
            merged.entry(name.clone()).or_insert(Base::Any);
        }
    }
    env.locals = merged;
    env.native_values = first.native_values.clone();
    env.native_values.retain(|name, value| {
        branches[1..].iter().all(|branch| {
            branch
                .native_values
                .get(name)
                .is_some_and(|other| value.same(other))
        })
    });
    env.bound_methods = first.bound_methods.clone();
    env.bound_methods.retain(|name, method| {
        branches[1..]
            .iter()
            .all(|branch| branch.bound_methods.get(name) == Some(method))
    });
    env.erased_bound_methods = branches
        .iter()
        .flat_map(|branch| {
            branch
                .bound_methods
                .keys()
                .chain(branch.erased_bound_methods.iter())
        })
        .filter(|name| !env.bound_methods.contains_key(*name))
        .cloned()
        .collect();
}

fn merge_loop_env(env: &mut TypeEnv, body: &TypeEnv) {
    for (name, original) in &mut env.locals {
        if let Some(updated) = body.locals.get(name) {
            *original = Base::join(original.clone(), updated.clone());
        }
    }
    for name in body.locals.keys() {
        env.locals.entry(name.clone()).or_insert(Base::Any);
    }
    env.native_values.retain(|name, value| {
        body.native_values
            .get(name)
            .is_some_and(|other| value.same(other))
    });
    env.erased_bound_methods
        .extend(body.erased_bound_methods.iter().cloned());
    for name in env.bound_methods.keys().chain(body.bound_methods.keys()) {
        if env.bound_methods.get(name) != body.bound_methods.get(name) {
            env.erased_bound_methods.insert(name.clone());
        }
    }
    env.bound_methods
        .retain(|name, method| body.bound_methods.get(name) == Some(method));
}

fn check_match_exhaustiveness(
    span: sema_core::span::Span,
    scrutinee: &Base,
    arms: &[MatchArm],
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let mut covered = std::collections::BTreeSet::new();
    let mut catch_all = false;
    for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
        record_pattern_coverage(&arm.pattern, &mut covered, &mut catch_all);
    }
    if arms
        .iter()
        .filter(|arm| arm.guard.is_none())
        .any(|arm| pattern_is_irrefutable(&arm.pattern, scrutinee, reg))
    {
        return;
    }
    if catch_all {
        return;
    }
    let expected = match scrutinee {
        Base::Option(_) => ["None".to_string(), "Some".to_string()]
            .into_iter()
            .collect(),
        Base::Result(_, _) => ["Err".to_string(), "Ok".to_string()].into_iter().collect(),
        Base::Bool => ["false".to_string(), "true".to_string()]
            .into_iter()
            .collect(),
        Base::Named(name) => match reg.enums.get(name) {
            Some(variants) => variants.clone(),
            None => return,
        },
        Base::Str => {
            out.push((
                span,
                "non-exhaustive match for `str`; add an unguarded wildcard or binding case".into(),
            ));
            return;
        }
        _ => return,
    };
    let missing = expected.difference(&covered).cloned().collect::<Vec<_>>();
    if !missing.is_empty() {
        out.push((
            span,
            format!(
                "non-exhaustive match for `{}`; missing {}",
                show(scrutinee),
                missing
                    .iter()
                    .map(|variant| format!("`{variant}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
}

fn record_pattern_coverage(
    pattern: &Pattern,
    covered: &mut std::collections::BTreeSet<String>,
    catch_all: &mut bool,
) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Bind(_) => *catch_all = true,
        PatternKind::Literal(Lit::NoneLit) => {
            covered.insert("None".into());
        }
        PatternKind::Literal(Lit::Bool(value)) => {
            covered.insert(value.to_string());
        }
        PatternKind::Ctor { path, .. } => {
            if let Some(variant) = path.last() {
                covered.insert(variant.clone());
            }
        }
        PatternKind::Or(patterns) => {
            for pattern in patterns {
                record_pattern_coverage(pattern, covered, catch_all);
            }
        }
        PatternKind::Literal(_) | PatternKind::Regex(_) | PatternKind::Tuple(_) => {}
    }
}

fn infer_expr(expression: &Expr, reg: &Registry, env: &TypeEnv) -> Base {
    match &expression.kind {
        ExprKind::Lit(literal) => base_of_lit(literal),
        ExprKind::Name(name) => {
            if let Some(ty) = env
                .native_values
                .get(name)
                .and_then(|value| value.source_type(reg))
            {
                return ty;
            }
            if let Some(local) = env.locals.get(name) {
                return local.clone();
            }
            let imported = reg.imported_fns.borrow();
            if let Some(signature) = imported.get(name).or_else(|| reg.function(name)) {
                let Some(effects) = &signature.effects else {
                    // A callable value with an unknown row is not proven pure.
                    return Base::Any;
                };
                return Base::Function {
                    params: signature
                        .params
                        .iter()
                        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
                        .map(|(_, ty, _, _)| ty.clone())
                        .collect(),
                    ret: Box::new(signature.ret.clone()),
                    effects: effects.clone(),
                };
            }
            if reg.types.contains(name) {
                Base::Named(name.clone())
            } else {
                Base::Any
            }
        }
        ExprKind::FString(_) | ExprKind::SqlString(_) => Base::Str,
        ExprKind::List(items) => infer_collection(items, reg, env, Base::List, Base::ListOf),
        ExprKind::Set(items) => infer_collection(items, reg, env, Base::FiniteSet, Base::SetOf),
        ExprKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| infer_expr(item, reg, env))
                .collect(),
        ),
        ExprKind::Dict(entries) => {
            let Some((first_key, first_value)) = entries.first() else {
                return Base::Dict;
            };
            let mut key = infer_expr(first_key, reg, env);
            let mut value = infer_expr(first_value, reg, env);
            for (next_key, next_value) in &entries[1..] {
                key = Base::join(key, infer_expr(next_key, reg, env));
                value = Base::join(value, infer_expr(next_value, reg, env));
            }
            Base::DictOf(Box::new(key), Box::new(value))
        }
        ExprKind::Attr { obj, name } => {
            if let Some(NativeValue::Embedded(members)) = known_native_value(obj, env, reg) {
                return members
                    .get(name)
                    .and_then(Option::as_ref)
                    .and_then(|value| value.source_type(reg))
                    .unwrap_or(Base::Any);
            }
            if let ExprKind::Name(namespace) = &obj.kind {
                if namespace == "math" && reg.native_math.get() {
                    if let Some(signature) = crate::native_registry::math_member(name) {
                        return native_return_from_input(signature.returns, Base::Any);
                    }
                }
                if let Some(variants) = reg.enums.get(namespace) {
                    if variants.contains(name) {
                        return Base::Named(namespace.clone());
                    }
                }
            }
            let receiver = infer_expr(obj, reg, env);
            if name == "value_si" && quantity_dims(&receiver).is_some() {
                return Base::Float;
            }
            if let Base::Signal(payload) = receiver {
                if name == "wait" {
                    return Base::Function {
                        params: Vec::new(),
                        ret: payload,
                        effects: BTreeSet::new(),
                    };
                }
            }
            if let Base::Named(type_name) = infer_expr(obj, reg, env) {
                if let Some(field) = reg
                    .structs
                    .get(&type_name)
                    .or_else(|| reg.suite_fields.get(&type_name))
                    .and_then(|fields| fields.iter().find(|field| field.name == *name))
                {
                    return field.ty.clone();
                }
                if reg.suites.get(&type_name) == Some(&SuiteKind::Component) {
                    if let Some(signature) = reg
                        .methods
                        .get(&type_name)
                        .and_then(|methods| methods.get(name))
                    {
                        if let Some(effects) = &signature.effects {
                            return Base::Function {
                                params: signature
                                    .params
                                    .iter()
                                    .map(|(_, ty, _, _)| ty.clone())
                                    .collect(),
                                ret: Box::new(signature.ret.clone()),
                                effects: effects.clone(),
                            };
                        }
                    }
                }
            }
            Base::Any
        }
        ExprKind::Index { obj, index } => {
            let object = infer_expr(obj, reg, env);
            match object {
                Base::ListOf(item) | Base::SetOf(item) => *item,
                Base::DictOf(_, value) => *value,
                Base::TupleOf(items) => match &index.kind {
                    ExprKind::Lit(Lit::Int(index)) if *index >= 0 => {
                        items.get(*index as usize).cloned().unwrap_or(Base::Any)
                    }
                    _ => Base::union(items),
                },
                Base::Tensor { element, rank } => Base::Tensor {
                    element,
                    rank: rank.map(|rank| rank.saturating_sub(1)),
                },
                Base::Str => Base::Str,
                Base::Bytes => Base::Int,
                _ => Base::Any,
            }
        }
        ExprKind::Slice { obj, .. } => infer_expr(obj, reg, env),
        ExprKind::Call { func, args } => infer_call(func, args, reg, env),
        ExprKind::Unary { op, expr } => match op {
            UnaryOp::Not | UnaryOp::TruthNot | UnaryOp::SemNot => Base::Bool,
            UnaryOp::Neg | UnaryOp::BitNot => infer_expr(expr, reg, env),
        },
        ExprKind::Binary { op, left, right } => {
            let left_type = infer_expr(left, reg, env);
            let right_type = infer_expr(right, reg, env);
            quantity_binary_type(*op, &left_type, &right_type, right)
                .unwrap_or_else(|| binary_type(*op, left_type, right_type, reg))
        }
        ExprKind::Sim { .. } | ExprKind::Is { .. } | ExprKind::Semantics(_) => Base::Bool,
        ExprKind::Tap { value, .. } => infer_expr(value, reg, env),
        ExprKind::Try(inner) => match infer_expr(inner, reg, env) {
            Base::Option(value) | Base::Result(value, _) => *value,
            _ => Base::Any,
        },
        ExprKind::Cond { then, else_, .. } => {
            Base::join(infer_expr(then, reg, env), infer_expr(else_, reg, env))
        }
        ExprKind::Lambda { params, body } => {
            let mut child = env.clone();
            let params = params
                .iter()
                .map(|param| {
                    let ty = param
                        .ty
                        .as_ref()
                        .map(|ty| base_of(ty, &reg.types, &reg.traits))
                        .unwrap_or(Base::Any);
                    child.set(param.name.clone(), ty.clone());
                    ty
                })
                .collect();
            Base::Function {
                params,
                ret: Box::new(infer_expr(body, reg, &child)),
                effects: Default::default(),
            }
        }
        ExprKind::Parallel {
            stream,
            iterable,
            op,
            init,
            lambda,
            ..
        } => {
            let input = infer_expr(iterable, reg, env);
            let output = match infer_expr(lambda, reg, env) {
                Base::Function { ret, .. } => *ret,
                _ => Base::Any,
            };
            if *stream {
                return Base::Any; // admission rejects the unsupported stream spelling
            }
            match op.as_str() {
                "map" => match input {
                    Base::Tensor { rank, .. } => Base::Tensor {
                        element: Box::new(output),
                        rank,
                    },
                    _ => Base::ListOf(Box::new(output)),
                },
                "filter" => input,
                "find" => Base::Option(Box::new(iterable_item(input))),
                "any" | "all" => Base::Bool,
                "reduce" => init
                    .as_deref()
                    .map(|value| infer_expr(value, reg, env))
                    .unwrap_or(output),
                _ => Base::Any,
            }
        }
        ExprKind::ParallelComprehension(inner) => infer_expr(inner, reg, env),
        ExprKind::Comprehension {
            kind,
            key,
            value,
            pattern,
            iter,
            ..
        } => {
            let mut child = env.clone();
            bind_pattern(
                pattern,
                iterable_item(infer_expr(iter, reg, env)),
                reg,
                &mut child,
            );
            match kind {
                ComprehensionKind::List => Base::ListOf(Box::new(infer_expr(key, reg, &child))),
                ComprehensionKind::Set => Base::SetOf(Box::new(infer_expr(key, reg, &child))),
                ComprehensionKind::Dict => Base::DictOf(
                    Box::new(infer_expr(key, reg, &child)),
                    Box::new(
                        value
                            .as_deref()
                            .map(|value| infer_expr(value, reg, &child))
                            .unwrap_or(Base::Any),
                    ),
                ),
            }
        }
        ExprKind::Spawn(inner) => {
            Base::Named(format!("Task[{}]", infer_expr(inner, reg, env).display()))
        }
        ExprKind::Validate { value, .. } | ExprKind::Spread(value) => infer_expr(value, reg, env),
        ExprKind::Inject { ty, .. } => base_of(ty, &reg.types, &reg.traits),
        ExprKind::SemIndex { .. } => Base::Any,
    }
}

fn infer_collection(
    items: &[Expr],
    reg: &Registry,
    env: &TypeEnv,
    empty: Base,
    wrap: fn(Box<Base>) -> Base,
) -> Base {
    let Some(first) = items.first() else {
        return empty;
    };
    let mut item_type = infer_expr(first, reg, env);
    for item in &items[1..] {
        item_type = Base::join(item_type, infer_expr(item, reg, env));
    }
    wrap(Box::new(item_type))
}

fn callable_name<'a>(expr: &'a Expr, env: &TypeEnv) -> Option<std::borrow::Cow<'a, str>> {
    match &expr.kind {
        ExprKind::Name(name) => Some(std::borrow::Cow::Borrowed(name)),
        ExprKind::Attr { obj, name } => match &obj.kind {
            ExprKind::Name(root) if !env.locals.contains_key(root) => {
                Some(std::borrow::Cow::Owned(format!("{root}.{name}")))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Direct calls and captured native callables share semantic return inference.
fn native_semantic_return(
    row: &crate::native_registry::NativeSignature,
    receiver: Option<&Base>,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Base {
    if let Some(receiver) = receiver {
        if let Some(result) = native_receiver_return(receiver, row.name, args, reg, env) {
            return result;
        }
    }
    if row.module == crate::native_registry::NativeModule::Builtin {
        if let Some(result) = quantity_builtin_type(row.name, args) {
            return result;
        }
    }
    if row.module == crate::native_registry::NativeModule::Math {
        if let Some(result) = quantity_math_type(row.name, args, reg, env) {
            return result;
        }
    }
    native_call_return(row, args, reg, env)
}

fn native_receiver_return(
    receiver: &Base,
    name: &str,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Option<Base> {
    match (receiver, name) {
        (Base::Str, "encode") => return Some(Base::Bytes),
        (Base::Bytes, "decode") => return Some(Base::Str),
        _ => {}
    }
    if let Some(result) =
        quantity_dims(receiver).and_then(|dims| quantity_method_type(dims, name, args))
    {
        return Some(result);
    }
    if let Base::Tensor { element, rank } = receiver {
        if name == "map" {
            let output = args
                .args
                .first()
                .map(|callback| match infer_expr(callback, reg, env) {
                    Base::Function { ret, .. } => *ret,
                    _ => Base::Any,
                })
                .unwrap_or(Base::Any);
            return Some(Base::Tensor {
                element: Box::new(output),
                rank: *rank,
            });
        }
        // Receiver slots are absent from the public call arguments. Every
        // positional argument is an extra operand; axis/keepdims still apply.
        return Some(
            tensor_reduction_member(name)
                .and_then(|signature| ReductionElement::of(signature.returns))
                .and_then(|kind| {
                    tensor_reduction_type(
                        kind.apply((**element).clone()),
                        *rank,
                        args.args.len(),
                        args,
                    )
                })
                .unwrap_or(Base::Any),
        );
    }
    None
}

fn infer_call(func: &Expr, args: &CallArgs, reg: &Registry, env: &TypeEnv) -> Base {
    let imported = match &func.kind {
        ExprKind::Name(name) => env.native_values.get(name).cloned(),
        ExprKind::Attr { obj, name } => match known_native_value(obj, env, reg) {
            Some(NativeValue::Embedded(members)) => members.get(name).cloned().flatten(),
            _ => match known_native_value(func, env, reg) {
                Some(value @ NativeValue::Source(_)) => Some(value),
                _ => None,
            },
        },
        _ => None,
    };
    match imported {
        Some(NativeValue::Callable(row, receiver)) => {
            return native_semantic_return(row, receiver.as_deref(), args, reg, env)
        }
        Some(NativeValue::Source(source)) => {
            if let Some(signature) = source.signature(reg) {
                return infer_function_return(signature, args, reg, env);
            }
        }
        _ => {}
    }
    if let Some((_, _, signature)) = known_bound_method(func, env, reg) {
        return infer_function_return(signature, args, reg, env);
    }
    if let Some(name) = callable_name(func, env) {
        if !env.locals.contains_key(name.as_ref()) {
            if let Some(signature) = reg.imported_fns.borrow().get(name.as_ref()) {
                return infer_function_return(signature, args, reg, env);
            }
        }
    }
    if let ExprKind::Name(name) = &func.kind {
        if env.locals.contains_key(name) {
            if let Some(NativeValue::Callable(row, receiver)) = env.native_values.get(name) {
                return native_semantic_return(row, receiver.as_deref(), args, reg, env);
            }
            return match env.get(name) {
                Base::Function { ret, .. } => *ret,
                _ => Base::Any,
            };
        }
        // Runtime name lookup resolves declared callables and types before the
        // prelude. Keep static inference aligned so user declarations may
        // intentionally shadow constructor-like builtins such as `signal`.
        if let Some(signature) = reg.function(name) {
            return infer_function_return(signature, args, reg, env);
        }
        if reg.types.contains(name) {
            return Base::Named(name.clone());
        }
        match name.as_str() {
            "Some" => {
                return Base::Option(Box::new(
                    args.args
                        .first()
                        .map(|argument| infer_expr(argument, reg, env))
                        .unwrap_or(Base::Any),
                ))
            }
            "Ok" => {
                return Base::Result(
                    Box::new(
                        args.args
                            .first()
                            .map(|argument| infer_expr(argument, reg, env))
                            .unwrap_or(Base::Any),
                    ),
                    Box::new(Base::Any),
                )
            }
            "Err" => {
                return Base::Result(
                    Box::new(Base::Any),
                    Box::new(
                        args.args
                            .first()
                            .map(|argument| infer_expr(argument, reg, env))
                            .unwrap_or(Base::Any),
                    ),
                )
            }
            "map" => {
                let output = args
                    .args
                    .first()
                    .map(|callback| match infer_expr(callback, reg, env) {
                        Base::Function { ret, .. } => *ret,
                        _ => Base::Any,
                    })
                    .unwrap_or(Base::Any);
                return match args.args.get(1).map(|input| infer_expr(input, reg, env)) {
                    Some(Base::Tensor { rank, .. }) => Base::Tensor {
                        element: Box::new(output),
                        rank,
                    },
                    _ => Base::ListOf(Box::new(output)),
                };
            }
            "signal" => return Base::Signal(Box::new(Base::Any)),
            "bytes" => return Base::Bytes,
            "list"
                if args.args.len() == 1 && infer_expr(&args.args[0], reg, env) == Base::Bytes =>
            {
                return Base::ListOf(Box::new(Base::Int))
            }
            "QQ" | "Rational" | "rational" => return Base::Rational,
            "FiniteSet" | "set" => {
                return Base::SetOf(Box::new(
                    args.args
                        .first()
                        .map(|argument| infer_expr(argument, reg, env))
                        .unwrap_or(Base::Any),
                ))
            }
            _ => {}
        }
        // A local binding of the name wins at runtime, so neither an imported
        // callable nor a quantity builtin answers for it then.
        if !env.locals.contains_key(name) {
            if let Some(signature) = reg.imported_fns.borrow().get(name) {
                return infer_function_return(signature, args, reg, env);
            }
            if let Some(ty) = quantity_builtin_type(name, args) {
                return ty;
            }
        }
        if let Some(signature) = crate::native_registry::builtin_member(name) {
            return native_call_return(signature, args, reg, env);
        }
    }
    if let ExprKind::Attr { obj, name } = &func.kind {
        if let Some(NativeValue::Namespace(module)) = known_native_value(obj, env, reg) {
            if let Some(signature) = crate::native_registry::namespace_member(module.label(), name)
            {
                return native_semantic_return(signature, None, args, reg, env);
            }
        }
        if let ExprKind::Name(namespace) = &obj.kind {
            if let Some(signature) = reg
                .services
                .get(namespace)
                .and_then(|methods| methods.get(name))
            {
                return infer_function_return(signature, args, reg, env);
            }
            if let Some(variants) = reg.enums.get(namespace) {
                if variants.contains(name) {
                    return Base::Named(namespace.clone());
                }
            }
        }
        let receiver = infer_expr(obj, reg, env);
        if let Some(result) = native_receiver_return(&receiver, name, args, reg, env) {
            return result;
        }
    }
    match infer_expr(func, reg, env) {
        Base::Function { ret, .. } => *ret,
        _ => Base::Any,
    }
}

fn infer_function_return(
    signature: &FnSig,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Base {
    let normal = signature
        .params
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let mut substitutions = BTreeMap::new();
    for (argument, (_, expected, _, _)) in args.args.iter().zip(&normal) {
        let actual = infer_expr(argument, reg, env);
        let _ = bind_type_variables(expected, &actual, &mut substitutions);
    }
    for (keyword, argument) in &args.kwargs {
        if let Some((_, expected, _, _)) = normal
            .iter()
            .find(|(parameter, _, _, _)| parameter == keyword)
        {
            let actual = infer_expr(argument, reg, env);
            let _ = bind_type_variables(expected, &actual, &mut substitutions);
        }
    }
    instantiate_type(&signature.ret, &substitutions)
}

/// The registry row behind a tensor reduction method call. `product` is the
/// spelled-out alias the runtime accepts for `prod`; every other reduction
/// method shares its free-function name.
fn tensor_reduction_member(name: &str) -> Option<&'static crate::native_registry::NativeSignature> {
    use crate::native_registry::ShapeBehavior;
    let name = if name == "product" { "prod" } else { name };
    crate::native_registry::builtin_member(name)
        .filter(|signature| signature.shape == ShapeBehavior::Reduction)
}

/// What a reduction produces per surviving cell — the same answer for a tensor
/// cell and for a list element.
#[derive(Clone, Copy)]
enum ReductionElement {
    /// Value reductions (`sum`, `min`, `max`, `prod`) keep the input element
    /// type.
    Input,
    /// `mean` divides, and division leaves the integers: the runtime answers
    /// the rational `2/1` for `mean([1, 3])` and the float `1.5` for
    /// `mean([1.0, 2.0])`.
    Exact,
    /// Index reductions (`argmin`, `argmax`) answer `int`.
    Index,
    /// Predicate reductions (`all`, `any`) answer `bool`.
    Predicate,
}

impl ReductionElement {
    /// The axis-aware reduction return kinds. `None` marks a row that shares
    /// `ShapeBehavior::Reduction` without reducing along an axis — `dot`,
    /// interpolation, symbolic summation — so the ordinary return mapping
    /// applies there instead.
    fn of(returns: crate::native_registry::ReturnKind) -> Option<Self> {
        use crate::native_registry::ReturnKind;
        match returns {
            ReturnKind::MatchInput | ReturnKind::NumberOrTensor => Some(Self::Input),
            ReturnKind::RationalOrTensor => Some(Self::Exact),
            ReturnKind::IntOrTensor => Some(Self::Index),
            ReturnKind::BoolOrTensor => Some(Self::Predicate),
            _ => None,
        }
    }

    /// Result element type for a tensor cell or list element of type `element`.
    fn apply(self, element: Base) -> Base {
        match self {
            Self::Input => element,
            Self::Exact => match element {
                Base::Int => Base::Rational,
                element => element,
            },
            Self::Index => Base::Int,
            Self::Predicate => Base::Bool,
        }
    }
}

/// The single rule every spelling of a tensor reduction follows — free
/// function, `math.` member, and receiver method alike. Without `axis` and
/// without `keepdims` the reduction collapses to the scalar `element`;
/// `keepdims=true` preserves the input rank; a bare `axis` drops exactly one
/// dimension. This mirrors the runtime kernels: for a rank-2 `m`, `sum(m)` is
/// a scalar, `sum(m, axis=0)` is rank-1, and `sum(m, keepdims=true)` stays
/// rank-2.
///
/// `extra_operands` counts positional arguments other than the tensor being
/// reduced. The runtime rejects every one of them — `min(t, u)`, `t.min(u)`
/// and `sum(t, 1.0)` all raise `TypeError` — so a non-zero count is not a
/// reduction call at all and answers `None`.
fn tensor_reduction_type(
    element: Base,
    rank: Option<usize>,
    extra_operands: usize,
    args: &CallArgs,
) -> Option<Base> {
    if extra_operands > 0 {
        return None;
    }
    let axis = args.kwargs.iter().any(|(keyword, value)| {
        keyword == "axis" && !matches!(value.kind, ExprKind::Lit(Lit::NoneLit))
    });
    let keepdims = args.kwargs.iter().any(|(keyword, value)| {
        keyword == "keepdims" && matches!(value.kind, ExprKind::Lit(Lit::Bool(true)))
    });
    if !axis && !keepdims {
        return Some(element);
    }
    Some(Base::Tensor {
        element: Box::new(element),
        rank: if keepdims {
            rank
        } else {
            rank.map(|value| value.saturating_sub(1))
        },
    })
}

/// Static result of calling a native registry member: tensor reductions go
/// through [`tensor_reduction_type`], list/tuple reductions through
/// [`sequence_reduction_element`], shape constructors through
/// [`shape_argument_rank`], and everything else maps the row's return kind
/// over the first argument's type.
fn native_call_return(
    signature: &crate::native_registry::NativeSignature,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Base {
    use crate::native_registry::{ArgDomain, ReturnKind, ShapeBehavior};
    if signature.returns == ReturnKind::Tensor {
        if let Some(rank) = shape_argument_rank(signature, args) {
            return Base::Tensor {
                element: Box::new(Base::Float),
                rank: Some(rank),
            };
        }
    }
    let input = args
        .args
        .first()
        .map(|argument| infer_expr(argument, reg, env))
        .unwrap_or(Base::Any);
    let reduction = (signature.shape == ShapeBehavior::Reduction)
        .then(|| ReductionElement::of(signature.returns))
        .flatten();
    // `prod`/`argmin`/`argmax` declare `("tensor", TensorLike)` and the runtime
    // answers `prod expects exactly one Tensor` for a list, so only the rows
    // that admit an ordinary iterable take the sequence path.
    let iterable_row = !matches!(signature.params.first(), Some((_, ArgDomain::TensorLike)));
    match (reduction, input) {
        (Some(kind), Base::Tensor { element, rank }) => {
            // The reduced tensor is `args[0]`; anything after it is an extra
            // operand the runtime rejects, exactly as for the receiver form.
            let extra = args.args.len().saturating_sub(1);
            tensor_reduction_type(kind.apply(*element), rank, extra, args).unwrap_or(Base::Any)
        }
        (Some(kind), input) if iterable_row => {
            match sequence_reduction_element(signature, &input, args, reg, env) {
                Some(element) => kind.apply(element),
                None => native_return_from_input(signature.returns, input),
            }
        }
        (_, input) => native_return_from_input(signature.returns, input),
    }
}

/// The element a list or tuple reduction collapses to, widened by any operand
/// the row *declares* as taking part in the result.
///
/// Runtime-measured: `min([1, 2, 3])` is `1` and `min([1.0, 2])` is `1.0`, so
/// the answer is the element, never the container the old `MatchInput` mapping
/// echoed. `sum([1, 2], start=0.5)` is `3.5`, and `sum` is the one row that
/// declares a second parameter (`("start", Number)`), so only its extra
/// operand joins in — `min`'s extra positionals are variadic comparison
/// operands, not a seed. `FiniteSet` is absent on purpose: the runtime answers
/// `sum expects an iterable, got FiniteSet`.
fn sequence_reduction_element(
    signature: &crate::native_registry::NativeSignature,
    input: &Base,
    args: &CallArgs,
    reg: &Registry,
    env: &TypeEnv,
) -> Option<Base> {
    let mut element = match input {
        Base::ListOf(element) => (**element).clone(),
        Base::TupleOf(items) => items.iter().cloned().reduce(Base::join)?,
        Base::List | Base::Tuple => Base::Any,
        _ => return None,
    };
    for (index, (name, _)) in signature.params.iter().enumerate().skip(1) {
        let seed = args.args.get(index).or_else(|| {
            args.kwargs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value)
        });
        if let Some(seed) = seed {
            element = Base::join(element, infer_expr(seed, reg, env));
        }
    }
    Some(element)
}

/// The rank a shape constructor produces, taken from the *length* of its
/// `shape` argument rather than that argument's nesting depth.
///
/// `ones([2, 3])` and `reshape(t, [2, 3])` are rank 2 — `collection_rank`
/// would answer 1, because a shape list is a description of the result, not
/// data laid out in it. The registry marks the argument: the parameter is
/// named `shape` (`eye`'s scalar dimension is named `n`, and `eye(2)` is 2x2
/// rather than rank 1, so it must not take this path), and it may sit at any
/// index — `reshape`/`broadcast_to` put it second. A non-literal shape leaves
/// the rank unknown, exactly as before.
fn shape_argument_rank(
    signature: &crate::native_registry::NativeSignature,
    args: &CallArgs,
) -> Option<usize> {
    use crate::native_registry::ArgDomain;
    let index = signature
        .params
        .iter()
        .position(|(name, domain)| *name == "shape" && *domain == ArgDomain::Shape)?;
    match &args.args.get(index)?.kind {
        ExprKind::List(items) | ExprKind::Tuple(items) => Some(items.len()),
        _ => None,
    }
}

fn native_return_from_input(returns: crate::native_registry::ReturnKind, input: Base) -> Base {
    use crate::native_registry::ReturnKind;
    let tensor = |rank| Base::Tensor {
        element: Box::new(Base::Float),
        rank,
    };
    let complex_tensor = |rank| Base::Tensor {
        element: Box::new(Base::Any),
        rank,
    };
    let matrix = || tensor(Some(2));
    let vector = || tensor(Some(1));
    match returns {
        ReturnKind::Any | ReturnKind::Rounded | ReturnKind::Proof | ReturnKind::LeanCheck => {
            Base::Any
        }
        ReturnKind::Bool | ReturnKind::Truth => Base::Bool,
        ReturnKind::Float => Base::Float,
        ReturnKind::ExactInt => Base::Int,
        ReturnKind::Rational => Base::Rational,
        ReturnKind::MatchInput => input,
        ReturnKind::IntOrTensor => match input {
            Base::Tensor { rank, .. } => tensor(rank),
            _ => Base::Int,
        },
        ReturnKind::Number => match input {
            Base::Int | Base::Rational | Base::Float => input,
            _ => Base::Float,
        },
        ReturnKind::NumberOrTensor => match input {
            Base::Tensor { .. } | Base::Int | Base::Rational | Base::Float => input,
            _ => Base::Float,
        },
        // `mean`: division leaves the integers, so an exact scalar answers
        // `rational`; a float or a tensor is unchanged.
        ReturnKind::RationalOrTensor => match input {
            Base::Int => Base::Rational,
            Base::Tensor { .. } | Base::Rational | Base::Float => input,
            _ => Base::Float,
        },
        ReturnKind::Tensor => tensor(collection_rank(&input)),
        ReturnKind::Vector => vector(),
        ReturnKind::ComplexAwareVector => complex_tensor(Some(1)),
        ReturnKind::Matrix => matrix(),
        ReturnKind::ComplexAwareMatrix => complex_tensor(Some(2)),
        ReturnKind::ComplexAwareScalar => Base::union([Base::Float, Base::Named("complex".into())]),
        ReturnKind::SparseMatrixRecord => Base::Named("SparseMatrix".into()),
        ReturnKind::VectorOrMatrix => tensor(None),
        ReturnKind::SparseProduct => {
            Base::union([Base::Named("SparseMatrix".into()), vector(), matrix()])
        }
        ReturnKind::SparseLu => Base::TupleOf(vec![
            Base::Named("SparseMatrix".into()),
            Base::Named("SparseMatrix".into()),
            Base::ListOf(Box::new(Base::Int)),
        ]),
        ReturnKind::SparseEigen => Base::TupleOf(vec![
            Base::Float,
            vector(),
            Base::Float,
            Base::Int,
            Base::Bool,
        ]),
        ReturnKind::ScalarOrVector => Base::union([Base::Float, vector()]),
        ReturnKind::BoolOrTensor => match input {
            Base::Tensor { rank, .. } => Base::Tensor {
                element: Box::new(Base::Bool),
                rank,
            },
            _ => Base::Bool,
        },
        ReturnKind::Text => Base::Str,
        ReturnKind::IntList => Base::ListOf(Box::new(Base::Int)),
        ReturnKind::FloatList => Base::ListOf(Box::new(Base::Float)),
        ReturnKind::NumberList | ReturnKind::Factorization => Base::ListOf(Box::new(Base::Any)),
        ReturnKind::MatrixPair => Base::TupleOf(vec![matrix(), matrix()]),
        ReturnKind::ComplexAwareMatrixPair => {
            Base::TupleOf(vec![complex_tensor(Some(2)), complex_tensor(Some(2))])
        }
        ReturnKind::ComplexAwareLu => Base::TupleOf(vec![
            complex_tensor(Some(2)),
            complex_tensor(Some(2)),
            Base::ListOf(Box::new(Base::Int)),
        ]),
        ReturnKind::ComplexAwareEigenPair => Base::TupleOf(vec![vector(), complex_tensor(Some(2))]),
        ReturnKind::ComplexAwareSvdTriple => Base::TupleOf(vec![
            complex_tensor(Some(2)),
            vector(),
            complex_tensor(Some(2)),
        ]),
        ReturnKind::ComplexAwareLeastSquares => Base::TupleOf(vec![
            complex_tensor(Some(1)),
            Base::Float,
            Base::Int,
            vector(),
        ]),
        ReturnKind::SymmetricEigenPair => Base::TupleOf(vec![vector(), matrix()]),
        ReturnKind::NumberPair => Base::TupleOf(vec![Base::Any, Base::Any]),
        ReturnKind::ExactIntPair => Base::TupleOf(vec![Base::Int, Base::Int]),
        ReturnKind::QuantityPair => {
            let quantity = match input {
                Base::Quantity(dims) => Base::Quantity(dims),
                _ => Base::Quantity(None),
            };
            Base::TupleOf(vec![quantity.clone(), quantity])
        }
        ReturnKind::TopologySummary => Base::TupleOf(vec![
            Base::ListOf(Box::new(Base::Int)),
            Base::ListOf(Box::new(Base::Int)),
            Base::Int,
        ]),
        ReturnKind::NestedIntList => Base::ListOf(Box::new(Base::ListOf(Box::new(Base::Int)))),
        ReturnKind::GraphPath => {
            Base::TupleOf(vec![Base::Float, Base::ListOf(Box::new(Base::Int))])
        }
        ReturnKind::SvdTriple => Base::TupleOf(vec![matrix(), vector(), matrix()]),
        ReturnKind::LeastSquares => Base::TupleOf(vec![vector(), Base::Float, Base::Int, vector()]),
        ReturnKind::SymbolicConditional
        | ReturnKind::OdeSolution
        | ReturnKind::ApproxVector
        | ReturnKind::LinearProgram
        | ReturnKind::OptimizationProgram => Base::Named(returns.display().into()),
        ReturnKind::Domain("quantity") => Base::Quantity(None),
        ReturnKind::Domain(name) => Base::Named(name.into()),
        ReturnKind::FiniteSet => Base::FiniteSet,
    }
}

fn collection_rank(ty: &Base) -> Option<usize> {
    match ty {
        Base::Tensor { rank, .. } => *rank,
        Base::ListOf(item) => collection_rank(item).unwrap_or(0).checked_add(1),
        Base::TupleOf(items) if !items.is_empty() => {
            let rank = collection_rank(&items[0]).unwrap_or(0);
            items
                .iter()
                .all(|item| collection_rank(item).unwrap_or(0) == rank)
                .then(|| rank.saturating_add(1))
        }
        _ => None,
    }
}

fn tensor_arithmetic_type(left: &Base, right: &Base) -> Option<Base> {
    let scalar = |ty: &Base| matches!(ty, Base::Int | Base::Rational | Base::Float);
    match (left, right) {
        (tensor @ Base::Tensor { .. }, scalar_ty) if scalar(scalar_ty) => Some(tensor.clone()),
        (scalar_ty, tensor @ Base::Tensor { .. }) if scalar(scalar_ty) => Some(tensor.clone()),
        (Base::Tensor { .. }, Base::Tensor { .. }) => Some(Base::join(left.clone(), right.clone())),
        _ => None,
    }
}

/// `xs * 3` / `3 * xs` — the sequence types the runtime actually repeats.
///
/// Tuples are deliberately absent: `Interp::binary_values` answers
/// `unsupported operands for Mul: tuple and int`, so admitting them here would
/// hand `(1, 2) * 3` a `tuple` type and a clean bill of health for a program
/// that dies at runtime. This is the single source for both the inferred type
/// (`binary_type`) and the legality verdict (`OperandRule::Product`).
fn repeated_sequence_type(left: &Base, right: &Base) -> Option<Base> {
    match (left, right) {
        (sequence @ (Base::List | Base::ListOf(_) | Base::Str), Base::Int)
        | (Base::Int, sequence @ (Base::List | Base::ListOf(_) | Base::Str)) => {
            Some(sequence.clone())
        }
        _ => None,
    }
}

enum OperatorMatch<'a> {
    None,
    One(&'a OperatorSig),
    Ambiguous,
}

fn operator_match<'a>(
    reg: &'a Registry,
    op: BinOp,
    left: &Base,
    right: &Base,
) -> OperatorMatch<'a> {
    let symbol = crate::interp::op_symbol(op);
    let left_is_struct = matches!(left, Base::Named(name) if reg.structs.contains_key(name));
    if symbol.is_empty() || !left_is_struct || matches!(right, Base::Any) {
        return OperatorMatch::None;
    }
    let mut matches = reg.operators.iter().filter(|signature| {
        signature.op == symbol && &signature.left == left && &signature.right == right
    });
    let Some(first) = matches.next() else {
        return OperatorMatch::None;
    };
    if matches.next().is_some() {
        OperatorMatch::Ambiguous
    } else {
        OperatorMatch::One(first)
    }
}

fn binary_type(op: BinOp, left: Base, right: Base, reg: &Registry) -> Base {
    match operator_match(reg, op, &left, &right) {
        OperatorMatch::One(signature) => return signature.ret.clone(),
        OperatorMatch::Ambiguous => return Base::Any,
        OperatorMatch::None => {}
    }
    match op {
        BinOp::Eq
        | BinOp::NotEq
        | BinOp::Lt
        | BinOp::LtEq
        | BinOp::Gt
        | BinOp::GtEq
        | BinOp::In
        | BinOp::NotIn
        | BinOp::Subset
        | BinOp::ProperSubset
        | BinOp::Superset
        | BinOp::Or
        | BinOp::And
        | BinOp::TruthOr
        | BinOp::TruthAnd
        | BinOp::TruthXor
        | BinOp::Implies
        | BinOp::Iff
        | BinOp::Xor
        | BinOp::SemLt
        | BinOp::SemGt
        | BinOp::SemLe
        | BinOp::SemGe
        | BinOp::SemNe
        | BinOp::SemIn
        | BinOp::SemAnd
        | BinOp::SemOr
        | BinOp::SemXor => Base::Bool,
        BinOp::SetUnion
        | BinOp::SetIntersection
        | BinOp::SetDifference
        | BinOp::SymmetricDifference
        | BinOp::SemAdd
        | BinOp::SemSub => Base::join(left, right),
        BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => Base::Int,
        BinOp::Div => tensor_arithmetic_type(&left, &right).unwrap_or(Base::Float),
        BinOp::Mul => repeated_sequence_type(&left, &right)
            .or_else(|| tensor_arithmetic_type(&left, &right))
            .unwrap_or_else(|| Base::join(left, right)),
        BinOp::Add | BinOp::Sub | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
            tensor_arithmetic_type(&left, &right).unwrap_or_else(|| Base::join(left, right))
        }
    }
}

fn check_equation(equation: &EquationDef, reg: &Registry, out: &mut Vec<Finding>) {
    let mut env = TypeEnv::default();
    for parameter in &equation.params {
        let ty = parameter
            .ty
            .as_ref()
            .map(|ty| base_of(ty, &reg.types, &reg.traits))
            .unwrap_or(Base::Any);
        env.set(parameter.name.clone(), ty);
    }
    let mut result = (Base::Bool, equation.span);
    for item in &equation.body {
        let expression = match &item.kind {
            EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                expr
            }
        };
        check_equation_expr(expression, out);
        match &item.kind {
            EqItemKind::Define { name, params, expr } => {
                let (binding, item_result) = if let Some(params) = params {
                    let mut child = env.clone();
                    let param_types = params
                        .iter()
                        .map(|parameter| {
                            let ty = parameter
                                .ty
                                .as_ref()
                                .map(|ty| base_of(ty, &reg.types, &reg.traits))
                                .unwrap_or(Base::Any);
                            child.set(parameter.name.clone(), ty.clone());
                            ty
                        })
                        .collect();
                    (
                        Base::Function {
                            params: param_types,
                            ret: Box::new(infer_equation_expr(expr, &child)),
                            effects: Default::default(),
                        },
                        Base::Bool,
                    )
                } else {
                    let value = infer_equation_expr(expr, &env);
                    (value.clone(), value)
                };
                env.set(name.clone(), binding);
                result = (item_result, expression.span);
            }
            EqItemKind::Return(expression) => {
                result = (infer_equation_expr(expression, &env), expression.span);
                break;
            }
            EqItemKind::Expr(expression) => {
                result = (infer_equation_expr(expression, &env), expression.span);
            }
        }
    }
    if let Some(expected) = equation
        .ret
        .as_ref()
        .map(|ty| base_of(ty, &reg.types, &reg.traits))
    {
        if result.0.conflicts_with(&expected) {
            out.push((
                result.1,
                format!(
                    "returns `{}` but equation `{}` declares `{}`",
                    show(&result.0),
                    equation.name,
                    show(&expected)
                ),
            ));
        }
    }
}

fn infer_equation_expr(expression: &MathExpr, env: &TypeEnv) -> Base {
    match &expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => Base::Int,
        MathKind::Decimal(_) => Base::Rational,
        MathKind::Bool(_) => Base::Bool,
        MathKind::Str(_) => Base::Str,
        MathKind::Infinity => Base::Float,
        MathKind::Name(name) => env.get(name),
        MathKind::Attr { .. } => Base::Any,
        MathKind::Index { obj, index } => match infer_equation_expr(obj, env) {
            Base::ListOf(item) | Base::SetOf(item) => *item,
            Base::TupleOf(items) => match &index.kind {
                MathKind::Int(index) => usize::try_from(*index)
                    .ok()
                    .and_then(|index| items.get(index).cloned())
                    .unwrap_or(Base::Any),
                _ => Base::union(items),
            },
            Base::Tensor { element, rank } => match rank {
                Some(0 | 1) => *element,
                Some(rank) => Base::Tensor {
                    element,
                    rank: Some(rank - 1),
                },
                None => Base::Tensor {
                    element,
                    rank: None,
                },
            },
            _ => Base::Any,
        },
        MathKind::Call { func, args } => {
            if let MathKind::Name(name) = &func.kind {
                if let Base::Function { ret, .. } = env.get(name) {
                    return *ret;
                }
            }
            let name = match &func.kind {
                MathKind::Name(name) => Some(name.clone()),
                MathKind::Attr { obj, name } => match &obj.kind {
                    MathKind::Name(namespace) => Some(format!("{namespace}.{name}")),
                    _ => None,
                },
                _ => None,
            };
            name.and_then(|name| {
                crate::native_registry::equation_member(&name).map(|signature| (name, signature))
            })
            .map(|(name, signature)| {
                let input = args
                    .first()
                    .map(|argument| infer_equation_expr(argument, env))
                    .unwrap_or(Base::Any);
                // `solve(matrix, rhs)` shares its name with symbolic
                // `solve(expr, var)` (LANGUAGE §5 symbolic verbs). A first
                // argument that is not matrix-shaped selects the symbolic verb,
                // whose result this registry row does not describe, so the
                // checker claims nothing about it.
                if name == "solve"
                    && !matches!(input, Base::Tensor { .. } | Base::ListOf(_) | Base::List)
                {
                    return Base::Any;
                }
                native_return_from_input(signature.returns, input)
            })
            .unwrap_or(Base::Any)
        }
        MathKind::List(items) => Base::ListOf(Box::new(Base::union(
            items.iter().map(|item| infer_equation_expr(item, env)),
        ))),
        MathKind::Tuple(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| infer_equation_expr(item, env))
                .collect(),
        ),
        MathKind::SetLit(_) | MathKind::SetBuilder { .. } => Base::FiniteSet,
        MathKind::Range { .. } => Base::ListOf(Box::new(Base::Int)),
        MathKind::Interval { .. } => Base::Named("Interval".into()),
        MathKind::Unary { op, expr } => match op {
            MathUnary::Not => Base::Bool,
            MathUnary::Neg => infer_equation_expr(expr, env),
            MathUnary::Sqrt | MathUnary::Cbrt => match infer_equation_expr(expr, env) {
                Base::Tensor { element, rank } => Base::Tensor { element, rank },
                _ => Base::Rational,
            },
        },
        MathKind::Binary { op, left, right } => {
            let left = infer_equation_expr(left, env);
            let right = infer_equation_expr(right, env);
            match op {
                MathBin::Eq
                | MathBin::Ne
                | MathBin::Lt
                | MathBin::Le
                | MathBin::Gt
                | MathBin::Ge
                | MathBin::And
                | MathBin::Or
                | MathBin::Xor
                | MathBin::Implies
                | MathBin::Iff
                | MathBin::In
                | MathBin::NotIn
                | MathBin::Subset
                | MathBin::SubsetEq
                | MathBin::Superset => Base::Bool,
                MathBin::Div => match (&left, &right) {
                    (Base::Tensor { .. }, _) | (_, Base::Tensor { .. }) => Base::join(left, right),
                    _ => Base::Rational,
                },
                _ => Base::join(left, right),
            }
        }
        MathKind::Abs(expression)
        | MathKind::Transpose(expression)
        | MathKind::Diff {
            target: expression, ..
        } => infer_equation_expr(expression, env),
        MathKind::Norm { .. } | MathKind::Inner(_, _) | MathKind::Integral { .. } => Base::Float,
        MathKind::BigOp { op, body, .. } => match op {
            BigOpKind::UnionN | BigOpKind::InterN => Base::FiniteSet,
            BigOpKind::Sum | BigOpKind::Prod => infer_equation_expr(body, env),
        },
        MathKind::Quant { .. } => Base::Bool,
        MathKind::Opt { op, body, .. } => match op {
            OptKind::Min | OptKind::Max | OptKind::Sup | OptKind::Inf => {
                infer_equation_expr(body, env)
            }
            OptKind::Argmin | OptKind::Argmax => Base::Any,
        },
        MathKind::Limit { body, .. } => infer_equation_expr(body, env),
        MathKind::Factorial(expression) => match infer_equation_expr(expression, env) {
            Base::Int => Base::Int,
            _ => Base::Any,
        },
    }
}

fn check_equation_items(items: &[EqItem], out: &mut Vec<Finding>) {
    for item in items {
        match &item.kind {
            EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                check_equation_expr(expr, out)
            }
        }
    }
}

fn check_equation_expr(expression: &MathExpr, out: &mut Vec<Finding>) {
    match &expression.kind {
        MathKind::Attr { obj, .. }
        | MathKind::Unary { expr: obj, .. }
        | MathKind::Abs(obj)
        | MathKind::Transpose(obj)
        | MathKind::Factorial(obj)
        | MathKind::Diff { target: obj, .. } => check_equation_expr(obj, out),
        MathKind::Index { obj, index }
        | MathKind::Binary {
            left: obj,
            right: index,
            ..
        }
        | MathKind::Inner(obj, index)
        | MathKind::Range { lo: obj, hi: index }
        | MathKind::Interval { lo: obj, hi: index } => {
            check_equation_expr(obj, out);
            check_equation_expr(index, out);
        }
        MathKind::Norm { expr, p } => {
            check_equation_expr(expr, out);
            if let Some(p) = p {
                check_equation_expr(p, out);
            }
        }
        MathKind::Call { func, args } => {
            check_equation_expr(func, out);
            for argument in args {
                check_equation_expr(argument, out);
            }
            // Mirror the evaluator's callee normalization: `ns.member(...)`
            // dispatches as the dotted registry key (e.g. `sparse.matmul`).
            let name = match &func.kind {
                MathKind::Name(name) => name.clone(),
                MathKind::Attr { obj, name } => match &obj.kind {
                    MathKind::Name(namespace) => format!("{namespace}.{name}"),
                    _ => return,
                },
                _ => return,
            };
            let name = name.as_str();
            let Some(signature) = crate::native_registry::equation_member(name) else {
                return;
            };
            if !signature.accepts_positional(args.len()) {
                out.push((
                    expression.span,
                    format!(
                        "`{name}` expects {}, got {} — signature: `{}`",
                        signature.arity_phrase(),
                        args.len(),
                        signature.signature()
                    ),
                ));
                return;
            }
            for (index, argument) in args.iter().enumerate() {
                let domain = signature.call_param_domain(index, args.len());
                if equation_literal_outside_domain(domain, argument) {
                    out.push((
                        argument.span,
                        format!(
                            "argument {} of `{name}` expects {}, got `{}`",
                            index + 1,
                            domain.label(),
                            equation_literal_name(argument)
                        ),
                    ));
                }
            }
        }
        MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
            for item in items {
                check_equation_expr(item, out);
            }
        }
        MathKind::SetBuilder { binder, pred } | MathKind::Quant { binder, pred, .. } => {
            check_equation_expr(&binder.domain, out);
            check_equation_expr(pred, out);
        }
        MathKind::BigOp { binder, body, .. } => {
            check_equation_expr(&binder.domain, out);
            check_equation_expr(body, out);
        }
        MathKind::Integral { lo, hi, body, .. } => {
            check_equation_expr(lo, out);
            check_equation_expr(hi, out);
            check_equation_expr(body, out);
        }
        MathKind::Opt {
            binder,
            body,
            constraints,
            ..
        } => {
            if let Some(binder) = binder {
                check_equation_expr(&binder.domain, out);
            }
            check_equation_expr(body, out);
            for constraint in constraints {
                check_equation_expr(constraint, out);
            }
        }
        MathKind::Limit { to, body, .. } => {
            check_equation_expr(to, out);
            check_equation_expr(body, out);
        }
        MathKind::Int(_)
        | MathKind::BigInt(_)
        | MathKind::Decimal(_)
        | MathKind::Bool(_)
        | MathKind::Str(_)
        | MathKind::Infinity
        | MathKind::Name(_) => {}
    }
}

fn equation_literal_outside_domain(
    domain: crate::native_registry::ArgDomain,
    expression: &MathExpr,
) -> bool {
    use crate::native_registry::ArgDomain;
    if domain == ArgDomain::Roundable {
        return roundable_literal_outside_domain(expression);
    }
    // A dense real-or-complex matrix literal can only ever be real: equations
    // have no complex literal syntax, so the real matrix shape check applies.
    if matches!(domain, ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix) {
        return dense_real_matrix_literal_outside_domain(expression);
    }
    if matches!(
        domain,
        ArgDomain::NumericIterable
            | ArgDomain::ComplexNumericIterable
            | ArgDomain::ExactIntIterable
    ) {
        if let MathKind::List(items) | MathKind::Tuple(items) = &expression.kind {
            return items.iter().any(|item| {
                matches!(
                    item.kind,
                    MathKind::Bool(_)
                        | MathKind::Str(_)
                        | MathKind::List(_)
                        | MathKind::Tuple(_)
                        | MathKind::SetLit(_)
                )
            });
        }
    }
    let known = match expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => "int",
        MathKind::Decimal(_) | MathKind::Infinity => "number",
        MathKind::Bool(_) => "bool",
        MathKind::Str(_) => "str",
        MathKind::List(_) => "list",
        MathKind::Tuple(_) => "tuple",
        MathKind::SetLit(_) => "set",
        _ => return false,
    };
    match domain {
        ArgDomain::Number => !matches!(known, "int" | "number"),
        ArgDomain::NumberOrTensor | ArgDomain::TensorLike => {
            !matches!(known, "int" | "number" | "list" | "tuple")
        }
        ArgDomain::Roundable => unreachable!("handled before literal classification"),
        // Equation decimals are exact and may canonicalize to an integer at
        // runtime, so only an unmistakably non-numeric literal conflicts.
        ArgDomain::Int => !matches!(known, "int" | "number"),
        ArgDomain::Shape => !matches!(known, "int" | "list" | "tuple"),
        ArgDomain::NumericIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::ComplexNumericIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::ExactIntIterable => !matches!(known, "list" | "tuple"),
        ArgDomain::FiniteSet => known != "set",
        ArgDomain::FiniteSetFamily => !matches!(known, "list" | "tuple" | "set"),
        ArgDomain::TruthOrBool => known != "bool",
        ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix => {
            unreachable!("handled before literal classification")
        }
        // No literal is ever a sparse matrix; only `sparse(...)` builds one.
        ArgDomain::SparseMatrix => true,
        ArgDomain::Callable => true,
        ArgDomain::StrictText => known != "str",
        ArgDomain::List => known != "list",
        ArgDomain::Text | ArgDomain::Any => false,
    }
}

fn dense_real_matrix_literal_outside_domain(expression: &MathExpr) -> bool {
    let MathKind::List(rows) = &expression.kind else {
        return matches!(
            expression.kind,
            MathKind::Int(_)
                | MathKind::BigInt(_)
                | MathKind::Decimal(_)
                | MathKind::Bool(_)
                | MathKind::Str(_)
                | MathKind::Tuple(_)
                | MathKind::SetLit(_)
                | MathKind::Infinity
        );
    };
    let Some(first) = rows.first() else {
        return true;
    };
    let MathKind::List(first) = &first.kind else {
        return true;
    };
    let columns = first.len();
    columns == 0
        || rows.iter().any(|row| {
            let MathKind::List(values) = &row.kind else {
                return true;
            };
            values.len() != columns
                || values.iter().any(|value| {
                    matches!(
                        value.kind,
                        MathKind::Bool(_)
                            | MathKind::Str(_)
                            | MathKind::Infinity
                            | MathKind::List(_)
                            | MathKind::Tuple(_)
                            | MathKind::SetLit(_)
                            | MathKind::SetBuilder { .. }
                            | MathKind::Range { .. }
                            | MathKind::Interval { .. }
                    )
                })
        })
}

fn roundable_literal_outside_domain(expression: &MathExpr) -> bool {
    match &expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) | MathKind::Decimal(_) | MathKind::Str(_) => false,
        MathKind::Bool(_) | MathKind::Infinity | MathKind::SetLit(_) => true,
        MathKind::List(items) | MathKind::Tuple(items) => {
            items.iter().any(roundable_literal_outside_domain)
        }
        _ => false,
    }
}

fn equation_literal_name(expression: &MathExpr) -> &'static str {
    match expression.kind {
        MathKind::Int(_) | MathKind::BigInt(_) => "int",
        MathKind::Decimal(_) | MathKind::Infinity => "number",
        MathKind::Bool(_) => "bool",
        MathKind::Str(_) => "str",
        MathKind::List(_) => "list",
        MathKind::Tuple(_) => "tuple",
        MathKind::SetLit(_) => "set",
        _ => "unknown",
    }
}

fn check_expr(expression: &Expr, reg: &Registry, env: &TypeEnv, out: &mut Vec<Finding>) {
    match &expression.kind {
        ExprKind::Call { func, args } => {
            if let ExprKind::Attr { obj, name } = &func.kind {
                if matches!(infer_expr(obj, reg, env), Base::Named(task) if task.starts_with("Task["))
                {
                    if !matches!(name.as_str(), "join" | "cancel" | "status") {
                        out.push((
                            func.span,
                            format!(
                                "Task has no method `{name}`; use join() -> Result[T, TaskError]"
                            ),
                        ));
                    } else if !args.args.is_empty() || !args.kwargs.is_empty() {
                        out.push((
                            expression.span,
                            "Task methods take no arguments".to_string(),
                        ));
                    }
                }
            }
            check_expr(func, reg, env, out);
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
            check_call(func, args, env, reg, out);
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Expr { expr, .. } = part {
                    check_expr(expr, reg, env, out);
                }
            }
        }
        ExprKind::Binary { op, left, right } => {
            check_expr(left, reg, env, out);
            check_expr(right, reg, env, out);
            check_binary_operands(*op, left, right, reg, env, out);
        }
        ExprKind::Sim { left, right, with } => {
            check_expr(left, reg, env, out);
            check_expr(right, reg, env, out);
            for (_, value) in with {
                check_expr(value, reg, env, out);
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::ParallelComprehension(expr)
        | ExprKind::Spawn(expr)
        | ExprKind::Spread(expr) => check_expr(expr, reg, env, out),
        ExprKind::Attr { obj, name } => {
            if let Some(NativeValue::Embedded(members)) = known_native_value(obj, env, reg) {
                if !members.contains_key(name) {
                    out.push((
                        expression.span,
                        format!("embedded module has no exported member `{name}`"),
                    ));
                }
            }
            if let Some(NativeValue::Namespace(module)) = known_native_value(obj, env, reg) {
                if crate::native_registry::namespace_member(module.label(), name).is_none() {
                    let message = if module == crate::native_registry::NativeModule::Math {
                        unknown_math_member_message(name)
                    } else {
                        format!("`{}` has no member `{name}`", module.label())
                    };
                    out.push((expression.span, message));
                }
            }
            if let Some(message) = unknown_member(obj, name, reg, env) {
                out.push((expression.span, message));
            }
            check_expr(obj, reg, env, out);
        }
        ExprKind::Index { obj, index } => {
            check_expr(obj, reg, env, out);
            check_expr(index, reg, env, out);
            let object = infer_expr(obj, reg, env);
            let index_type = infer_expr(index, reg, env);
            let expected = match object {
                Base::Dict | Base::DictOf(_, _) | Base::Any => None,
                Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
                | Base::Str
                | Base::Bytes => Some(Base::Int),
                _ => None,
            };
            if let Some(expected) = expected {
                if index_type.conflicts_with(&expected) {
                    out.push((
                        index.span,
                        format!("index expects `int`, got `{}`", show(&index_type)),
                    ));
                }
            }
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            check_expr(obj, reg, env, out);
            for component in [start, stop, step].into_iter().flatten() {
                check_expr(component, reg, env, out);
                let actual = infer_expr(component, reg, env);
                if actual.conflicts_with(&Base::Int) {
                    out.push((
                        component.span,
                        format!("slice component expects `int`, got `{}`", show(&actual)),
                    ));
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for item in items {
                check_expr(item, reg, env, out);
            }
        }
        ExprKind::Dict(entries) => {
            for (key, value) in entries {
                check_expr(key, reg, env, out);
                check_expr(value, reg, env, out);
            }
        }
        ExprKind::Tap { value, sink }
        | ExprKind::SemIndex {
            obj: value,
            query: sink,
        } => {
            check_expr(value, reg, env, out);
            check_expr(sink, reg, env, out);
        }
        ExprKind::Cond { then, cond, else_ } => {
            check_expr(then, reg, env, out);
            check_expr(cond, reg, env, out);
            check_expr(else_, reg, env, out);
        }
        ExprKind::Is { value, .. } => check_expr(value, reg, env, out),
        ExprKind::Lambda { params, body } => {
            let mut child = env.clone();
            for parameter in params {
                child.set(
                    parameter.name.clone(),
                    parameter
                        .ty
                        .as_ref()
                        .map(|ty| base_of(ty, &reg.types, &reg.traits))
                        .unwrap_or(Base::Any),
                );
            }
            check_expr(body, reg, &child, out);
        }
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            opts,
            ..
        } => {
            check_expr(iterable, reg, env, out);
            if let Some(init) = init {
                check_expr(init, reg, env, out);
            }
            check_expr(lambda, reg, env, out);
            for (key, option) in opts {
                if key != "on_error" {
                    check_expr(option, reg, env, out);
                }
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            pattern,
            iter,
            cond,
            ..
        } => {
            check_expr(iter, reg, env, out);
            let item_type = iterable_item(infer_expr(iter, reg, env));
            validate_pattern(pattern, &item_type, reg, out);
            let mut child = env.clone();
            bind_pattern(pattern, item_type, reg, &mut child);
            check_expr(key, reg, &child, out);
            if let Some(value) = value {
                check_expr(value, reg, &child, out);
            }
            if let Some(condition) = cond {
                check_expr(condition, reg, &child, out);
            }
        }
        ExprKind::Validate { value, body } => {
            check_expr(value, reg, env, out);
            check_block(body, reg, None, &mut env.clone(), out);
        }
        ExprKind::Semantics(args) => {
            for argument in &args.args {
                check_expr(argument, reg, env, out);
            }
            for (_, argument) in &args.kwargs {
                check_expr(argument, reg, env, out);
            }
        }
        ExprKind::Name(name) => {
            if let Some(message) = crate::interp::python_literal_fixit(name) {
                out.push((expression.span, message));
            }
        }
        ExprKind::Lit(_) | ExprKind::SqlString(_) | ExprKind::Inject { .. } => {}
    }
}

/// `obj.name` where `obj`'s static type is a struct or enum declared in view
/// and `name` is none of its members — the runtime's `AttributeError`
/// (`Interp::eval_attr`), reported before execution.
///
/// A struct's members are its fields and its methods (struct body, `impl`
/// blocks, and the defaults of every trait it conforms to); an enum value's
/// are `name` and its methods. Nothing is reported unless every source of
/// members is in view: a receiver of unknown or erased type, a bare type name
/// (`Color.red`, `Point.parse(...)` — the type, not an instance), or a type
/// conforming to a trait declared out of view (an imported `std.*` trait can
/// graft defaults the checker cannot see) is left to the runtime.
fn unknown_member(obj: &Expr, name: &str, reg: &Registry, env: &TypeEnv) -> Option<String> {
    if let ExprKind::Name(bare) = &obj.kind {
        if env.get(bare) == Base::Any && reg.types.contains(bare) {
            return None;
        }
    }
    let receiver = infer_expr(obj, reg, env);
    if receiver == Base::Bytes {
        return (name != "decode")
            .then(|| format!("`bytes` has no method `{name}`; its one method is `decode`"));
    }
    let Base::Named(type_name) = receiver else {
        return None;
    };
    let mut members: BTreeSet<&str> = BTreeSet::new();
    if let Some(fields) = reg
        .structs
        .get(&type_name)
        .or_else(|| reg.suite_fields.get(&type_name))
    {
        members.extend(fields.iter().map(|field| field.name.as_str()));
    } else if reg.enums.contains_key(&type_name) {
        members.insert("name");
    } else {
        return None;
    }
    let mut owners = vec![type_name.clone()];
    let mut queue: Vec<String> = reg
        .conformances
        .get(&type_name)
        .cloned()
        .unwrap_or_default();
    while let Some(trait_name) = queue.pop() {
        if owners.contains(&trait_name) {
            continue;
        }
        if !reg.traits.contains(&trait_name) {
            return None;
        }
        queue.extend(
            reg.supertraits
                .get(&trait_name)
                .cloned()
                .unwrap_or_default(),
        );
        owners.push(trait_name);
    }
    for owner in &owners {
        if let Some(methods) = reg.methods.get(owner) {
            members.extend(methods.keys().map(String::as_str));
        }
    }
    if members.contains(name) {
        return None;
    }
    let kind = if reg.structs.contains_key(&type_name) {
        "struct"
    } else if reg.suite_fields.contains_key(&type_name) {
        "suite"
    } else {
        "enum"
    };
    let suggestion = crate::resolve::did_you_mean(name, members.iter().copied())
        .map(|best| format!(" — did you mean `{best}`?"))
        .unwrap_or_default();
    Some(format!(
        "{kind} `{type_name}` has no field or method `{name}`{suggestion}"
    ))
}

fn check_call(func: &Expr, args: &CallArgs, env: &TypeEnv, reg: &Registry, out: &mut Vec<Finding>) {
    if let Some(NativeValue::Source(source)) = known_native_value(func, env, reg) {
        if let Some(signature) = source.signature(reg) {
            let name = callable_name(func, env)
                .map(|name| name.into_owned())
                .unwrap_or_else(|| source.name.clone());
            check_required_effects_from(
                func.span,
                &name,
                &crate::effect_demand::required_effects(&crate::effect_demand::Callee::user_fn(
                    signature.effects.as_ref(),
                    signature.foreign,
                )),
                Some(std::rc::Rc::clone(&source)),
                env,
                out,
            );
            check_signature_call(&name, func.span, signature, args, env, reg, out);
            return;
        }
    }
    if let Some((owner, method, signature)) = known_bound_method(func, env, reg) {
        let name = format!("{owner}.{method}");
        check_required_effects(
            func.span,
            &name,
            &crate::effect_demand::required_effects(&crate::effect_demand::Callee::user_fn(
                signature.effects.as_ref(),
                signature.foreign,
            )),
            env,
            out,
        );
        check_signature_call(&name, func.span, signature, args, env, reg, out);
        return;
    }
    if let Some(NativeValue::Callable(row, receiver)) = known_native_value(func, env, reg) {
        let qualified = if row.name == "*" {
            match &func.kind {
                ExprKind::Attr { name, .. } => format!("{}.{}", row.module.label(), name),
                ExprKind::Name(name) => name.clone(),
                _ => row.qualified_name(),
            }
        } else {
            row.qualified_name()
        };
        check_native_registry_call(func.span, &qualified, row, args, env, reg, out);
        if let Some(receiver) = receiver.as_deref() {
            if let Some(Some(dims)) = quantity_dims(receiver) {
                check_quantity_method(func.span, dims, row.name, args, out);
            }
        } else if let ExprKind::Attr { obj, name } = &func.kind {
            if let Some(Some(dims)) = quantity_dims(&infer_expr(obj, reg, env)) {
                check_quantity_method(func.span, dims, name, args, out);
            }
        }
        if row.module == crate::native_registry::NativeModule::Math {
            check_quantity_math_call(row.name, args, env, reg, out);
        }
        if let Some(parameter) = row.callback_parameter() {
            let callback = match parameter {
                crate::native_registry::CallbackParameter::Positional(index) => {
                    args.args.get(index)
                }
                crate::native_registry::CallbackParameter::Keyword(name) => args
                    .kwargs
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value),
            };
            if let Some(callback) =
                callback.filter(|callback| !matches!(callback.kind, ExprKind::Lit(Lit::NoneLit)))
            {
                let ty = infer_expr(callback, reg, env);
                let demand = match &ty {
                    Base::Function { effects, .. } => crate::effect_demand::required_effects(
                        &crate::effect_demand::Callee::function_value(effects),
                    ),
                    _ => crate::effect_demand::required_effects(
                        &crate::effect_demand::Callee::Dynamic,
                    ),
                };
                check_required_effects(callback.span, "native callback", &demand, env, out);
            }
        }
        return;
    }
    if let Some(name) = callable_name(func, env) {
        if !env.locals.contains_key(name.as_ref()) {
            if let Some(signature) = reg.imported_fns.borrow().get(name.as_ref()) {
                check_required_effects(
                    func.span,
                    name.as_ref(),
                    &crate::effect_demand::required_effects(
                        &crate::effect_demand::Callee::user_fn(
                            signature.effects.as_ref(),
                            signature.foreign,
                        ),
                    ),
                    env,
                    out,
                );
                check_signature_call(name.as_ref(), func.span, signature, args, env, reg, out);
                return;
            }
        }
    }
    if let ExprKind::Attr { obj, name } = &func.kind {
        if let ExprKind::Name(service_name) = &obj.kind {
            if let Some(methods) = reg.services.get(service_name) {
                if methods.contains_key(name) {
                    let qualified = Expr {
                        span: func.span,
                        kind: ExprKind::Name(format!("{service_name}.{name}")),
                    };
                    if env.local_services.contains(service_name) {
                        let mut interface_env = env.clone();
                        interface_env.ignored_effect_callee =
                            Some(format!("{service_name}.{name}"));
                        check_call(&qualified, args, &interface_env, reg, out);
                        match reg
                            .service_impl_effects
                            .get(service_name)
                            .and_then(|methods| methods.get(name))
                        {
                            Some(row) => check_required_effects(
                                func.span,
                                &format!("{service_name}.{name}"),
                                &crate::effect_demand::required_effects(
                                    &crate::effect_demand::Callee::service_impl(row.as_ref()),
                                ),
                                env,
                                out,
                            ),
                            None => out.push((
                                func.span,
                                format!(
                                    "container selects local service `{service_name}`, but `{service_name}.{name}` has no implementation"
                                ),
                            )),
                        }
                    } else {
                        check_call(&qualified, args, env, reg, out);
                    }
                } else {
                    out.push((
                        func.span,
                        format!("service `{service_name}` has no method `{name}`"),
                    ));
                }
                return;
            }
        }
        // A builtin namespace call (`fs.read(...)`), resolved the way the
        // runtime resolves it: a bare receiver nothing binds dispatches to the
        // prelude namespace or the imported stdlib module of that name. Verbs
        // whose authority is bound downstream (`lean`, `smt`, `cas`, `skills`,
        // `python`) come back undetermined and are gated at their own resource
        // check — never silently as purity.
        //
        // This only adds demand: the `native_*` signature checks below still
        // run, and no namespace appears in both tables, so nothing is reported
        // twice.
        let namespace = match &obj.kind {
            ExprKind::Name(receiver) => resolved_namespace(receiver, env, reg),
            _ => None,
        };
        if let Some(namespace) = &namespace {
            check_required_effects(
                func.span,
                &format!("{namespace}.{name}"),
                &crate::effect_demand::required_effects(
                    &crate::effect_demand::Callee::Namespaced {
                        ns: namespace,
                        op: name,
                    },
                ),
                env,
                out,
            );
        }
        if let ExprKind::Name(enum_name) = &obj.kind {
            if let Some(parameters) = reg.enum_payloads.get(&(enum_name.clone(), name.clone())) {
                check_enum_constructor_call(
                    func.span, enum_name, name, parameters, args, env, reg, out,
                );
                return;
            }
        }
        // Everything left is a method call. Its demand is the row of the method
        // it resolves to; a receiver whose type the checker could not pin down
        // leaves it undetermined, which is what stops inference from reading an
        // unanalysed method as pure.
        if namespace.is_none() {
            if let Some(Some(dims)) = quantity_dims(&infer_expr(obj, reg, env)) {
                check_quantity_method(func.span, dims, name, args, out);
            }
            check_method_effects(func.span, obj, name, env, reg, out);
        }
        return;
    }
    let ExprKind::Name(name) = &func.kind else {
        return;
    };

    if let Some(fields) = reg.structs.get(name) {
        if args.args.len() > fields.len() {
            out.push((
                func.span,
                format!(
                    "struct `{name}` has {} field(s) but {} positional values were given",
                    fields.len(),
                    args.args.len()
                ),
            ));
        }
        let mut supplied = std::collections::BTreeSet::new();
        for (index, argument) in args.args.iter().enumerate() {
            if let Some(field) = fields.get(index) {
                supplied.insert(field.name.as_str());
                let mut substitutions = BTreeMap::new();
                check_call_argument(
                    argument,
                    &field.ty,
                    env,
                    reg,
                    &mut substitutions,
                    &format!("field `{}` of struct `{name}`", field.name),
                    out,
                );
            }
        }
        for (keyword, argument) in &args.kwargs {
            let Some(field) = fields.iter().find(|field| field.name == *keyword) else {
                out.push((
                    argument.span,
                    format!("struct `{name}` has no field `{keyword}`"),
                ));
                continue;
            };
            if !supplied.insert(field.name.as_str()) {
                out.push((
                    argument.span,
                    format!("struct `{name}` got multiple values for field `{keyword}`"),
                ));
            }
            let mut substitutions = BTreeMap::new();
            check_call_argument(
                argument,
                &field.ty,
                env,
                reg,
                &mut substitutions,
                &format!("field `{keyword}` of struct `{name}`"),
                out,
            );
        }
        let missing = fields
            .iter()
            .filter(|field| !field.has_default && !supplied.contains(field.name.as_str()))
            .map(|field| format!("`{}`", field.name))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            out.push((
                func.span,
                format!(
                    "struct `{name}` is missing required field(s) {}",
                    missing.join(", ")
                ),
            ));
        }
        return;
    }
    if reg.suites.get(name) == Some(&SuiteKind::Component) && !env.locals.contains_key(name) {
        out.push((
            func.span,
            format!("component `{name}` is constructor-free; use `inject {name}`"),
        ));
        return;
    }
    if reg.types.contains(name) && !env.locals.contains_key(name) {
        return;
    }
    let signature = if env.locals.contains_key(name) {
        None
    } else {
        reg.function(name)
    };
    let Some(signature) = signature else {
        // Not a declared function. It is a free prelude builtin, a value of
        // function *type* (its demand is whatever that type's row says), or a
        // callee the checker cannot see at all. All three go through the demand
        // API so the last is recorded as undetermined rather than quietly
        // assumed effect-free.
        let callee_type = env.get(name);
        let callee = match &callee_type {
            Base::Function { effects, .. } => crate::effect_demand::Callee::function_value(effects),
            // Unbound and named by the prelude: `len(...)`, `tensor(...)`,
            // `generate(...)`. The builtin table is closed and total, so this
            // is real demand, not an unresolved callee.
            _ if !env.locals.contains_key(name) && crate::prelude::is_builtin(name) => {
                crate::effect_demand::Callee::Builtin { name }
            }
            _ => crate::effect_demand::Callee::Dynamic,
        };
        check_required_effects(
            func.span,
            name,
            &crate::effect_demand::required_effects(&callee),
            env,
            out,
        );
        if let Base::Function { params, .. } = &callee_type {
            check_function_value_call(name, func.span, params, args, env, reg, out);
        }
        return;
    };
    check_required_effects(
        func.span,
        name,
        &crate::effect_demand::required_effects(&crate::effect_demand::Callee::user_fn(
            signature.effects.as_ref(),
            signature.foreign,
        )),
        env,
        out,
    );

    check_signature_call(name, func.span, signature, args, env, reg, out);
}

fn check_signature_call(
    name: &str,
    span: sema_core::span::Span,
    signature: &FnSig,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let has_varargs = signature
        .params
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::VarArgs);
    let has_kwargs = signature
        .params
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::KwArgs);
    let normal = signature
        .params
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let required = normal
        .iter()
        .filter(|(_, _, has_default, _)| !has_default)
        .count();
    let positional = args.args.len();

    if !has_varargs && positional > normal.len() {
        out.push((
            span,
            format!(
                "`{name}` takes {} argument(s) but {positional} were given",
                normal.len()
            ),
        ));
    }

    let mut substitutions = BTreeMap::new();
    let mut seen_keywords = std::collections::BTreeSet::new();
    for (keyword, argument) in &args.kwargs {
        if !seen_keywords.insert(keyword.as_str()) {
            out.push((
                argument.span,
                format!("`{name}` received keyword `{keyword}` more than once"),
            ));
            continue;
        }
        match normal
            .iter()
            .enumerate()
            .find(|(_, (parameter, _, _, _))| parameter == keyword)
        {
            Some((index, (_, expected, _, _))) => {
                if index < positional {
                    out.push((
                        argument.span,
                        format!("`{name}` got multiple values for argument `{keyword}`"),
                    ));
                }
                check_call_argument(
                    argument,
                    expected,
                    env,
                    reg,
                    &mut substitutions,
                    &format!("argument `{keyword}` of `{name}`"),
                    out,
                );
            }
            None if !has_kwargs => out.push((
                argument.span,
                format!("`{name}` has no keyword parameter `{keyword}`"),
            )),
            None => {}
        }
    }

    let supplied_required = normal
        .iter()
        .enumerate()
        .filter(|(index, (parameter, _, has_default, _))| {
            !*has_default
                && (*index < positional
                    || args.kwargs.iter().any(|(keyword, _)| keyword == parameter))
        })
        .count();
    if supplied_required < required {
        out.push((
            span,
            format!(
                "`{name}` needs {required} required argument(s) but {supplied_required} were supplied"
            ),
        ));
    }

    for (index, argument) in args.args.iter().enumerate() {
        if let Some((parameter, expected, _, _)) = normal.get(index) {
            check_call_argument(
                argument,
                expected,
                env,
                reg,
                &mut substitutions,
                &argument_position(index, parameter, name, expected),
                out,
            );
        }
    }
}

/// `argument 2 of `f``, naming the parameter too when the slot states a
/// dimension (`argument 1 (`d`) of `f``), so a dimension finding says which
/// physical input was wrong.
fn argument_position(index: usize, parameter: &str, function: &str, expected: &Base) -> String {
    match expected {
        Base::Quantity(Some(_)) => {
            format!("argument {} (`{parameter}`) of `{function}`", index + 1)
        }
        _ => format!("argument {} of `{function}`", index + 1),
    }
}

fn check_enum_constructor_call(
    span: sema_core::span::Span,
    enum_name: &str,
    variant: &str,
    parameters: &[(String, Base, bool, ParamKind)],
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    let qualified = format!("{enum_name}.{variant}");
    if parameters.is_empty() {
        out.push((
            span,
            format!("`{qualified}` is a nullary enum value; drop the call parentheses"),
        ));
        return;
    }
    let normal = parameters
        .iter()
        .filter(|(_, _, _, kind)| *kind == ParamKind::Normal)
        .collect::<Vec<_>>();
    let has_varargs = parameters
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::VarArgs);
    let has_kwargs = parameters
        .iter()
        .any(|(_, _, _, kind)| *kind == ParamKind::KwArgs);
    if !has_varargs && args.args.len() > normal.len() {
        out.push((
            span,
            format!(
                "`{qualified}` takes {} positional argument(s) but {} were given",
                normal.len(),
                args.args.len()
            ),
        ));
    }

    let mut substitutions = BTreeMap::new();
    let mut supplied = std::collections::BTreeSet::new();
    for (index, argument) in args.args.iter().enumerate() {
        if let Some((name, expected, _, _)) = normal.get(index) {
            supplied.insert(name.as_str());
            check_call_argument(
                argument,
                expected,
                env,
                reg,
                &mut substitutions,
                &format!("argument {} of `{qualified}`", index + 1),
                out,
            );
        }
    }
    for (keyword, argument) in &args.kwargs {
        let Some((_, expected, _, _)) = normal
            .iter()
            .copied()
            .find(|(name, _, _, _)| name == keyword)
        else {
            if !has_kwargs {
                out.push((
                    argument.span,
                    format!("`{qualified}` has no keyword parameter `{keyword}`"),
                ));
            }
            continue;
        };
        if !supplied.insert(keyword.as_str()) {
            out.push((
                argument.span,
                format!("`{qualified}` got multiple values for argument `{keyword}`"),
            ));
        }
        check_call_argument(
            argument,
            expected,
            env,
            reg,
            &mut substitutions,
            &format!("argument `{keyword}` of `{qualified}`"),
            out,
        );
    }
    let missing = normal
        .iter()
        .filter(|(name, _, has_default, _)| !*has_default && !supplied.contains(name.as_str()))
        .map(|(name, _, _, _)| format!("`{name}`"))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        out.push((
            span,
            format!(
                "`{qualified}` is missing required argument(s) {}",
                missing.join(", ")
            ),
        ));
    }
}

fn check_function_value_call(
    name: &str,
    span: sema_core::span::Span,
    params: &[Base],
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    if !env.erased_bound_methods.contains(name)
        && (args.args.len() != params.len() || !args.kwargs.is_empty())
    {
        out.push((
            span,
            format!(
                "function value `{name}` expects {} positional argument(s), got {}",
                params.len(),
                args.args.len()
            ),
        ));
    }
    let mut substitutions = BTreeMap::new();
    for (index, (argument, expected)) in args.args.iter().zip(params).enumerate() {
        check_call_argument(
            argument,
            expected,
            env,
            reg,
            &mut substitutions,
            &format!("argument {} of `{name}`", index + 1),
            out,
        );
    }
}

fn check_call_argument(
    argument: &Expr,
    expected: &Base,
    env: &TypeEnv,
    registry: &Registry,
    substitutions: &mut BTreeMap<String, Base>,
    position: &str,
    findings: &mut Vec<Finding>,
) {
    if has_trait_constraints(expected) {
        check_slot(argument, expected, registry, position, findings);
    }
    let actual = infer_expr(argument, registry, env);
    if let Some((name, previous)) = bind_type_variables(expected, &actual, substitutions) {
        findings.push((
            argument.span,
            format!(
                "{position} infers type parameter `{name}` as `{}`, conflicting with earlier `{}`",
                show(&actual),
                show(&previous)
            ),
        ));
        return;
    }
    let expected = instantiate_type(expected, substitutions);
    if annotation_conflicts(&actual, &expected) {
        let message = match dimension_conflict(&actual, &expected) {
            Some((actual, expected)) => format!("{position} expects {expected}, got {actual}"),
            None => format!(
                "{position} expects `{}`, got `{}`",
                show(&expected),
                show(&actual)
            ),
        };
        findings.push((argument.span, message));
    }
}

fn bind_type_variables(
    expected: &Base,
    actual: &Base,
    substitutions: &mut BTreeMap<String, Base>,
) -> Option<(String, Base)> {
    match expected {
        Base::TypeVar { name, .. } => {
            if *actual == Base::Any {
                return None;
            }
            if let Some(previous) = substitutions.get(name) {
                if previous != actual {
                    return Some((name.clone(), previous.clone()));
                }
            } else {
                substitutions.insert(name.clone(), actual.clone());
            }
        }
        Base::ListOf(expected) | Base::SetOf(expected) => match actual {
            Base::ListOf(actual) | Base::SetOf(actual) => {
                return bind_type_variables(expected, actual, substitutions)
            }
            _ => {}
        },
        Base::DictOf(expected_key, expected_value) => {
            if let Base::DictOf(actual_key, actual_value) = actual {
                if let Some(conflict) = bind_type_variables(expected_key, actual_key, substitutions)
                {
                    return Some(conflict);
                }
                return bind_type_variables(expected_value, actual_value, substitutions);
            }
        }
        Base::TupleOf(expected) => {
            if let Base::TupleOf(actual) = actual {
                for (expected, actual) in expected.iter().zip(actual) {
                    if let Some(conflict) = bind_type_variables(expected, actual, substitutions) {
                        return Some(conflict);
                    }
                }
            }
        }
        Base::Tensor {
            element: expected, ..
        } => {
            if let Base::Tensor {
                element: actual, ..
            } = actual
            {
                return bind_type_variables(expected, actual, substitutions);
            }
        }
        Base::Option(expected) => match actual {
            Base::Option(actual) => return bind_type_variables(expected, actual, substitutions),
            Base::None => {}
            actual => return bind_type_variables(expected, actual, substitutions),
        },
        Base::Result(expected_ok, expected_error) => {
            if let Base::Result(actual_ok, actual_error) = actual {
                if let Some(conflict) = bind_type_variables(expected_ok, actual_ok, substitutions) {
                    return Some(conflict);
                }
                return bind_type_variables(expected_error, actual_error, substitutions);
            }
        }
        Base::Function {
            params: expected_params,
            ret: expected_ret,
            ..
        } => {
            if let Base::Function {
                params: actual_params,
                ret: actual_ret,
                ..
            } = actual
            {
                for (expected, actual) in expected_params.iter().zip(actual_params) {
                    if let Some(conflict) = bind_type_variables(expected, actual, substitutions) {
                        return Some(conflict);
                    }
                }
                return bind_type_variables(expected_ret, actual_ret, substitutions);
            }
        }
        Base::Union(types) => {
            if let Some(expected) = types
                .iter()
                .find(|expected| !actual.conflicts_with(expected))
            {
                return bind_type_variables(expected, actual, substitutions);
            }
        }
        _ => {}
    }
    None
}

fn instantiate_type(ty: &Base, substitutions: &BTreeMap<String, Base>) -> Base {
    match ty {
        Base::TypeVar { name, .. } => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Base::ListOf(item) => Base::ListOf(Box::new(instantiate_type(item, substitutions))),
        Base::DictOf(key, value) => Base::DictOf(
            Box::new(instantiate_type(key, substitutions)),
            Box::new(instantiate_type(value, substitutions)),
        ),
        Base::TupleOf(items) => Base::TupleOf(
            items
                .iter()
                .map(|item| instantiate_type(item, substitutions))
                .collect(),
        ),
        Base::SetOf(item) => Base::SetOf(Box::new(instantiate_type(item, substitutions))),
        Base::Tensor { element, rank } => Base::Tensor {
            element: Box::new(instantiate_type(element, substitutions)),
            rank: *rank,
        },
        Base::Option(item) => Base::Option(Box::new(instantiate_type(item, substitutions))),
        Base::Result(ok, error) => Base::Result(
            Box::new(instantiate_type(ok, substitutions)),
            Box::new(instantiate_type(error, substitutions)),
        ),
        Base::Union(items) => Base::union(
            items
                .iter()
                .map(|item| instantiate_type(item, substitutions)),
        ),
        Base::Function {
            params,
            ret,
            effects,
        } => Base::Function {
            params: params
                .iter()
                .map(|param| instantiate_type(param, substitutions))
                .collect(),
            ret: Box::new(instantiate_type(ret, substitutions)),
            effects: effects.clone(),
        },
        _ => ty.clone(),
    }
}

fn check_binary_operands(
    operator: BinOp,
    left: &Expr,
    right: &Expr,
    reg: &Registry,
    env: &TypeEnv,
    out: &mut Vec<Finding>,
) {
    let left_type = infer_expr(left, reg, env);
    let right_type = infer_expr(right, reg, env);
    match operator_match(reg, operator, &left_type, &right_type) {
        OperatorMatch::One(signature) => {
            check_required_effects(
                left.span.merge(right.span),
                &format!("operator{}", signature.op),
                &crate::effect_demand::required_effects(&crate::effect_demand::Callee::operator(
                    signature.effects.as_ref(),
                )),
                env,
                out,
            );
            return;
        }
        OperatorMatch::Ambiguous => {
            out.push((
                left.span.merge(right.span),
                format!(
                    "ambiguous operator overload `{}` for `{}` and `{}`",
                    crate::interp::op_symbol(operator),
                    show(&left_type),
                    show(&right_type)
                ),
            ));
            return;
        }
        OperatorMatch::None => {}
    }

    if let Some(message) = quantity_operand_error(operator, &left_type, &right_type, right) {
        out.push((left.span.merge(right.span), message));
        return;
    }

    if let OperandSupport::Rejected = binary_operand_support(reg, operator, &left_type, &right_type)
    {
        out.push((
            left.span.merge(right.span),
            format!(
                "operator `{operator:?}` is not defined for `{}` and `{}`",
                show(&left_type),
                show(&right_type)
            ),
        ));
    }
}

/// The verdict of the one operand-compatibility rule (§3.1).
enum OperandSupport {
    /// The operator has a meaning for this pair — either built in, or supplied
    /// by the author through an `operator` declaration or a trait conformance.
    Accepted,
    /// At least one side did not resolve to a concrete type. §3.1 keeps the
    /// checker quiet rather than guessing.
    Unresolved,
    /// Both sides are concrete and the operator has no meaning for them.
    Rejected,
}

/// What a binary operator admits as operands.
///
/// Every `BinOp` maps to exactly one rule in [`operand_rule`], so no operator
/// can go unchecked by omission: comparison used to fall through a `_ => false`
/// arm, which is why `float + str` was rejected while `float > str` reached the
/// runtime and died there with `cannot compare float and str`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OperandRule {
    /// `+` — the numeric tower, or two strs / two lists / two tuples.
    Sum,
    /// `-` `/` `//` `%` `**` — the numeric tower only.
    Arithmetic,
    /// `*` — the numeric tower, or a list/str repeated an `int` number of times.
    Product,
    /// `| ^ & << >>` — `int` operands, judged one side at a time. The numeric
    /// tower does *not* apply: the runtime answers
    /// `unsupported operands for BitOr: int and float`, so `rational`/`float`
    /// are as wrong here as `str` is.
    Bitwise,
    /// `< <= > >=` — the numeric tower (`1 < 2.0` is deliberate, §3.1), or two
    /// strs. Runtime authority: `Interp::binary_values` compares numeric
    /// scalars, tensors elementwise, and strs, and answers
    /// `cannot compare <left> and <right>` for every other pair.
    Ordering,
    /// `⊆ ⊂ ⊇ ∪ ∩ ∖ △` — two finite sets, as the runtime's
    /// `set operator expects FiniteSet operands` demands.
    SetAlgebra,
    /// `∧ ∨ ⊕ ⇒ ⇔` — three-valued logic over `bool`/`Truth` operands.
    Truth,
    /// `in` `not in` — any value probed against a container. The runtime
    /// answers `right operand of 'in' is not a container: <type>` for a
    /// non-container right-hand side, which is a type property, so the left
    /// operand is free and the right one is not.
    Membership,
    /// Total over the operand types the checker can name: structural equality
    /// answers for any pair, `and`/`or`/`xor` take the truthiness every value
    /// has, and the semantic (`~`) forms are model-judged. Rejecting here would
    /// be a false positive.
    Total,
}

fn operand_rule(operator: BinOp) -> OperandRule {
    match operator {
        BinOp::Add => OperandRule::Sum,
        BinOp::Sub | BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => {
            OperandRule::Arithmetic
        }
        BinOp::Mul => OperandRule::Product,
        BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => {
            OperandRule::Bitwise
        }
        BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => OperandRule::Ordering,
        BinOp::Subset
        | BinOp::ProperSubset
        | BinOp::Superset
        | BinOp::SetUnion
        | BinOp::SetIntersection
        | BinOp::SetDifference
        | BinOp::SymmetricDifference => OperandRule::SetAlgebra,
        BinOp::TruthAnd | BinOp::TruthOr | BinOp::TruthXor | BinOp::Implies | BinOp::Iff => {
            OperandRule::Truth
        }
        BinOp::In | BinOp::NotIn => OperandRule::Membership,
        BinOp::Eq
        | BinOp::NotEq
        | BinOp::And
        | BinOp::Or
        | BinOp::Xor
        | BinOp::SemLt
        | BinOp::SemGt
        | BinOp::SemLe
        | BinOp::SemGe
        | BinOp::SemNe
        | BinOp::SemIn
        | BinOp::SemAdd
        | BinOp::SemSub
        | BinOp::SemAnd
        | BinOp::SemOr
        | BinOp::SemXor => OperandRule::Total,
    }
}

/// The one operand-compatibility rule, consulted by every operator family.
///
/// Arithmetic and comparison both come through here, so they cannot answer the
/// same question differently again: resolution, the `operator`-overload escape
/// hatch and the trait-conformance escape hatch are written once, and the
/// operator only contributes which operand shapes it admits.
fn binary_operand_support(
    reg: &Registry,
    operator: BinOp,
    left: &Base,
    right: &Base,
) -> OperandSupport {
    let rule = operand_rule(operator);
    if matches!(rule, OperandRule::Total) {
        return OperandSupport::Accepted;
    }
    if operator_declared(reg, operator, left, right) || conformance_supplies(reg, rule, left, right)
    {
        return OperandSupport::Accepted;
    }
    rule.support(
        resolved(reg, left).then_some(left),
        resolved(reg, right).then_some(right),
    )
}

impl OperandRule {
    /// Whether this operator has a meaning for the operands, where `None` is a
    /// side the checker could not resolve. Each rule states its own tolerance
    /// for the unknown: the pair rules need both sides, `| ^ & << >>` condemns
    /// an evident non-integral side whatever the other side is, and `in` only
    /// ever constrains the container on the right.
    fn support(self, left: Option<&Base>, right: Option<&Base>) -> OperandSupport {
        let verdict = |admitted: bool| {
            if admitted {
                OperandSupport::Accepted
            } else {
                OperandSupport::Rejected
            }
        };
        match self {
            Self::Bitwise => {
                let integral = |ty: Option<&Base>| ty.is_none_or(integer);
                verdict(integral(left) && integral(right))
            }
            Self::Membership => verdict(right.is_none_or(container)),
            Self::Total => OperandSupport::Accepted,
            pair => {
                let (Some(left), Some(right)) = (left, right) else {
                    return OperandSupport::Unresolved;
                };
                verdict(pair.admits_pair(left, right))
            }
        }
    }

    /// Whether this operator has a meaning for a pair of *resolved* types.
    fn admits_pair(self, left: &Base, right: &Base) -> bool {
        match self {
            Self::Sum => {
                numeric_pair(left, right)
                    || matches!(
                        (left, right),
                        (Base::Str, Base::Str)
                            | (Base::Bytes, Base::Bytes)
                            | (Base::List | Base::ListOf(_), Base::List | Base::ListOf(_))
                            | (
                                Base::Tuple | Base::TupleOf(_),
                                Base::Tuple | Base::TupleOf(_)
                            )
                    )
            }
            Self::Arithmetic => numeric_pair(left, right),
            // The same `repeated_sequence_type` that types `xs * 3` decides
            // whether it is legal, so the two answers cannot drift.
            Self::Product => {
                numeric_pair(left, right) || repeated_sequence_type(left, right).is_some()
            }
            Self::Ordering => {
                numeric_pair(left, right) || matches!((left, right), (Base::Str, Base::Str))
            }
            Self::SetAlgebra => finite_set(left) && finite_set(right),
            Self::Truth => boolean(left) && boolean(right),
            Self::Bitwise | Self::Membership | Self::Total => {
                unreachable!("{self:?} states its own resolution policy in `support`")
            }
        }
    }
}

/// Whether the checker resolved this side concretely enough to judge the pair.
///
/// `any`, trait objects, type variables and function types never resolve. A
/// nominal type resolves only when the project declares it: native nominals
/// (`decimal`, `quantity`, `interval`, `complex`, `Truth`, ...) are named by the
/// checker but defined in the runtime's domain layer, whose operator surface
/// this rule does not model.
fn resolved(reg: &Registry, ty: &Base) -> bool {
    match ty {
        Base::Any
        | Base::Trait(_)
        | Base::TraitList(_)
        | Base::TypeVar { .. }
        | Base::Function { .. }
        | Base::Quantity(_) => false,
        Base::Named(name) => reg.structs.contains_key(name) || reg.enums.contains_key(name),
        // A union is only as resolved as its least-known member.
        Base::Union(members) => members.iter().all(|member| resolved(reg, member)),
        _ => true,
    }
}

/// Whether the author declared this operator for this operand pair.
///
/// Deliberately wider than [`operator_match`], which mirrors what the
/// interpreter dispatches today (`crate::interp::op_symbol` — `+ - * / //`).
/// Every spelling `operator_decl` accepts is evidence the author means the pair
/// to work, so the checker stays quiet where the runtime has not caught up.
/// Acceptance only: this never contributes an inferred type or an effect demand.
fn operator_declared(reg: &Registry, operator: BinOp, left: &Base, right: &Base) -> bool {
    let symbol = operator_symbol(operator);
    reg.operators.iter().any(|signature| {
        signature.op == symbol && &signature.left == left && &signature.right == right
    })
}

/// Whether a trait conformance supplies this operator's meaning (§3.9).
///
/// `Ord` is the ordering vocabulary (`examples/polymorphism/src/order.sema`);
/// `Registry::conforms` walks the supertrait chain, so an `Eq` obligation
/// inherited through `Ord` comes along. The bound is `compare(self, other:
/// Self)`, so it speaks for a pair of the *same* type and says nothing about
/// `Ver < 2`.
fn conformance_supplies(reg: &Registry, rule: OperandRule, left: &Base, right: &Base) -> bool {
    matches!(rule, OperandRule::Ordering)
        && left == right
        && matches!(left, Base::Named(name) if reg.conforms(name, "Ord"))
}

/// The infix spelling an `operator` declaration uses for each operator
/// (`Parser::operator_decl`): the token forms plus the `infix "<sym>"` string.
fn operator_symbol(operator: BinOp) -> &'static str {
    match operator {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Eq => "==",
        BinOp::NotEq => "!=",
        BinOp::Lt => "<",
        BinOp::LtEq => "<=",
        BinOp::Gt => ">",
        BinOp::GtEq => ">=",
        BinOp::In => "in",
        BinOp::NotIn => "not in",
        BinOp::And => "and",
        BinOp::Or => "or",
        BinOp::Xor => "xor",
        BinOp::Subset => "⊆",
        BinOp::ProperSubset => "⊂",
        BinOp::Superset => "⊇",
        BinOp::SetUnion => "∪",
        BinOp::SetIntersection => "∩",
        BinOp::SetDifference => "∖",
        BinOp::SymmetricDifference => "△",
        BinOp::TruthAnd => "∧",
        BinOp::TruthOr => "∨",
        BinOp::TruthXor => "⊕",
        BinOp::Implies => "⇒",
        BinOp::Iff => "⇔",
        BinOp::SemLt => "~<",
        BinOp::SemGt => "~>",
        BinOp::SemLe => "~<=",
        BinOp::SemGe => "~>=",
        BinOp::SemNe => "~!=",
        BinOp::SemIn => "~in",
        BinOp::SemAdd => "~+",
        BinOp::SemSub => "~-",
        BinOp::SemAnd => "~and",
        BinOp::SemOr => "~or",
        BinOp::SemXor => "~xor",
    }
}

/// Apply a category test through unions: a union belongs to a category only
/// when every member does, so an inferred `int | float` is not mistaken for a
/// category error and a mixed `list | int` is still refused as a container.
fn every(ty: &Base, category: fn(&Base) -> bool) -> bool {
    match ty {
        Base::Union(members) => members.iter().all(|member| every(member, category)),
        _ => category(ty),
    }
}

/// The numeric tower (§3.1): `int`, `rational` and `float` interoperate, and a
/// tensor is numeric elementwise.
fn numeric(ty: &Base) -> bool {
    every(ty, |ty| {
        matches!(
            ty,
            Base::Int | Base::Rational | Base::Float | Base::Tensor { .. }
        )
    })
}

fn numeric_pair(left: &Base, right: &Base) -> bool {
    numeric(left) && numeric(right)
}

fn finite_set(ty: &Base) -> bool {
    every(ty, |ty| matches!(ty, Base::FiniteSet | Base::SetOf(_)))
}

fn integer(ty: &Base) -> bool {
    every(ty, |ty| matches!(ty, Base::Int))
}

fn boolean(ty: &Base) -> bool {
    every(ty, |ty| matches!(ty, Base::Bool))
}

/// A right-hand side `in` can probe: what `Interp::binary_values` iterates or
/// searches before it answers `right operand of 'in' is not a container`.
fn container(ty: &Base) -> bool {
    every(ty, |ty| {
        matches!(
            ty,
            Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Dict
                | Base::DictOf(_, _)
                | Base::FiniteSet
                | Base::SetOf(_)
                | Base::Str
                | Base::Bytes
        )
    })
}

fn show(base: &Base) -> String {
    base.display()
}

// ----------------------------------------------------------------------------
// Native-module signature checking (§5.32; release contract §W3)
//
// `math.<member>` calls are validated against the declarative registry in
// `native_registry.rs`: unknown members, wrong arity, rejected keywords,
// constants called as functions, and literal arguments outside the declared
// domain are all certain errors. The gate is conservative but scoped: checks
// require an unaliased `import math` and an unshadowed top-level name in the
// SAME module, and are suppressed only inside function bodies that locally
// rebind `math` (see `check_fn_body`) — never for the whole project.
// ----------------------------------------------------------------------------

/// Whether native `math.` checking applies to this module.
fn native_math_active(module: &Module) -> bool {
    native_module_active(module, "math")
}

fn native_lean_active(module: &Module) -> bool {
    native_module_active(module, "lean")
}

fn native_smt_active(module: &Module) -> bool {
    native_module_active(module, "smt")
}
fn native_cas_active(module: &Module) -> bool {
    native_module_active(module, "cas")
}

fn native_latex_active(module: &Module) -> bool {
    native_module_active(module, "latex")
}

fn native_python_active(module: &Module) -> bool {
    native_module_active(module, "python")
}

fn native_module_active(module: &Module, module_name: &str) -> bool {
    let mut imported = false;
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Import {
                module: path,
                names,
                alias,
                ..
            } => {
                if alias.as_deref() == Some(module_name) {
                    return false;
                }
                if let Some(names) = names {
                    for (name, alias) in names {
                        if alias.as_deref().unwrap_or(name) == module_name {
                            return false;
                        }
                    }
                }
                if path.len() == 1 && path[0] == module_name && names.is_none() && alias.is_none() {
                    imported = true;
                }
            }
            DeclKind::Def(f) if f.name == module_name => return false,
            DeclKind::Agent(a) if a.callable.name == module_name => return false,
            DeclKind::Circuit(c) if c.callable.name == module_name => return false,
            DeclKind::Struct(s) if s.name == module_name => return false,
            DeclKind::Enum(e) if e.name == module_name => return false,
            DeclKind::Trait(t) if t.name == module_name => return false,
            DeclKind::Model { name, .. } if name == module_name => return false,
            DeclKind::Stmt(stmt) if stmt_binds_name(stmt, module_name) => return false,
            _ => {}
        }
    }
    imported
}

pub(crate) fn fn_binds_name(f: &FnDef, name: &str) -> bool {
    f.name == name || f.params.iter().any(|p| p.name == name) || block_binds_name(&f.body, name)
}

pub(crate) fn block_binds_name(block: &Block, name: &str) -> bool {
    block.iter().any(|stmt| stmt_binds_name(stmt, name))
}

pub(crate) fn stmt_binds_name(stmt: &Stmt, name: &str) -> bool {
    match &stmt.kind {
        StmtKind::Assign { target, .. } => match target {
            AssignTarget::Name(target) => target == name,
            AssignTarget::Pattern(pattern) => pattern_binds_name(pattern, name),
            AssignTarget::Expr(_) => false,
        },
        StmtKind::If { arms, else_ } => {
            arms.iter().any(|(_, block)| block_binds_name(block, name))
                || else_
                    .as_ref()
                    .is_some_and(|block| block_binds_name(block, name))
        }
        StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
            block_binds_name(body, name)
        }
        StmtKind::For { pattern, body, .. } => {
            pattern_binds_name(pattern, name) || block_binds_name(body, name)
        }
        StmtKind::Match { arms, .. } => arms
            .iter()
            .any(|arm| pattern_binds_name(&arm.pattern, name) || block_binds_name(&arm.body, name)),
        StmtKind::With { head, body } => {
            let head_binds = match head {
                WithHead::Bind { name: path, .. } => path.first().map(String::as_str) == Some(name),
                WithHead::Expr { as_, .. } => as_.as_deref() == Some(name),
                WithHead::Policy(_) => false,
            };
            head_binds || block_binds_name(body, name)
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            let head_binds = matches!(head, ExpectHead::Bind { name: bound, .. } if bound == name);
            head_binds
                || block_binds_name(body, name)
                || excepts.iter().any(|arm| {
                    arm.as_.as_deref() == Some(name) || block_binds_name(&arm.body, name)
                })
        }
        StmtKind::Def(f) => fn_binds_name(f, name),
        StmtKind::Directive { body, .. } => body
            .as_ref()
            .is_some_and(|block| block_binds_name(block, name)),
        _ => false,
    }
}

fn pattern_binds_name(pattern: &Pattern, name: &str) -> bool {
    match &pattern.kind {
        PatternKind::Bind(bound) => bound == name,
        PatternKind::Ctor { args, fields, .. } => {
            args.iter().any(|p| pattern_binds_name(p, name))
                || fields.iter().any(|(_, p)| pattern_binds_name(p, name))
        }
        PatternKind::Tuple(patterns) | PatternKind::Or(patterns) => {
            patterns.iter().any(|p| pattern_binds_name(p, name))
        }
        _ => false,
    }
}

/// The fix-it message for an unknown `math.` member.
fn unknown_math_member_message(attr: &str) -> String {
    if let Some(row) = crate::native_registry::equation_member(attr) {
        return format!(
            "`{attr}` is an equation-block operator — use it inside `equation:` items, not as `math.{attr}` (signature: `{}`)",
            row.signature()
        );
    }
    match crate::native_registry::suggest_math_member(attr) {
        Some(suggestion) => {
            format!("`math` has no member `{attr}` — did you mean `math.{suggestion}`?")
        }
        None => format!("`math` has no member `{attr}`"),
    }
}

fn check_native_registry_call(
    span: sema_core::span::Span,
    qualified: &str,
    row: &crate::native_registry::NativeSignature,
    args: &CallArgs,
    env: &TypeEnv,
    reg: &Registry,
    out: &mut Vec<Finding>,
) {
    use crate::native_registry as registry;
    if row.kind == registry::MemberKind::Constant {
        out.push((
            span,
            format!("`{qualified}` is a constant, not a function — drop the call parentheses"),
        ));
        return;
    }
    check_required_effects(
        span,
        qualified,
        &crate::effect_demand::required_effects(&crate::effect_demand::Callee::Native(row.effects)),
        env,
        out,
    );
    if let Err(message) = row.validate_arguments(
        args.args.len(),
        args.kwargs.iter().map(|(name, _)| name.as_str()),
    ) {
        let detail = message
            .split_once(' ')
            .map(|(_, detail)| detail)
            .unwrap_or(&message);
        out.push((
            span,
            format!("`{qualified}` {detail} — signature: `{}`", row.signature()),
        ));
    }
    for (index, argument) in args.args.iter().enumerate() {
        let actual = infer_expr(argument, reg, env);
        let domain = row.call_param_domain(index, args.args.len());
        if literal_outside_domain(domain, &actual) {
            out.push((
                argument.span,
                format!(
                    "argument {} of `{qualified}` expects {}, got `{}`",
                    index + 1,
                    domain_expectation(domain),
                    show(&actual)
                ),
            ));
        }
    }
}

/// Whether a literal of evident base type cannot inhabit the declared domain.
/// Sound: `Any` (unknown) never conflicts, and coercing domains accept what
/// the runtime coerces.
fn literal_outside_domain(domain: crate::native_registry::ArgDomain, base: &Base) -> bool {
    use crate::native_registry::ArgDomain;
    if matches!(
        base,
        Base::Any
            | Base::Named(_)
            | Base::Quantity(_)
            | Base::Trait(_)
            | Base::TraitList(_)
            | Base::TypeVar { .. }
    ) {
        return false;
    }
    if let Base::Union(types) = base {
        return types.iter().any(|ty| literal_outside_domain(domain, ty));
    }
    match domain {
        ArgDomain::Number => !matches!(base, Base::Int | Base::Rational | Base::Float),
        ArgDomain::NumberOrTensor => !matches!(
            base,
            Base::Int | Base::Rational | Base::Float | Base::Tensor { .. }
        ),
        ArgDomain::Roundable => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::Float
                | Base::Str
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
        ),
        ArgDomain::Int => !matches!(base, Base::Int | Base::Rational),
        ArgDomain::TensorLike => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::Float
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::Tensor { .. }
        ),
        ArgDomain::Shape => !matches!(
            base,
            Base::Int
                | Base::Rational
                | Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
        ),
        ArgDomain::NumericIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Tensor { .. }
        ),
        ArgDomain::ComplexNumericIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_) | Base::Tensor { .. }
        ),
        ArgDomain::ExactIntIterable => !matches!(
            base,
            Base::List | Base::ListOf(_) | Base::Tuple | Base::TupleOf(_)
        ),
        ArgDomain::FiniteSet => !matches!(base, Base::FiniteSet | Base::SetOf(_)),
        ArgDomain::FiniteSetFamily => !matches!(
            base,
            Base::List
                | Base::ListOf(_)
                | Base::Tuple
                | Base::TupleOf(_)
                | Base::FiniteSet
                | Base::SetOf(_)
        ),
        ArgDomain::TruthOrBool => !matches!(base, Base::Bool),
        ArgDomain::DenseRealMatrix | ArgDomain::DenseMatrix => {
            !matches!(base, Base::List | Base::ListOf(_) | Base::Tensor { .. })
        }
        ArgDomain::SparseMatrix => true,
        ArgDomain::Text => false,
        ArgDomain::StrictText => !matches!(base, Base::Str),
        ArgDomain::List => !matches!(base, Base::List | Base::ListOf(_)),
        ArgDomain::Callable => !matches!(base, Base::Function { .. }),
        ArgDomain::Any => false,
    }
}

/// Human wording for a domain in argument-mismatch messages.
fn domain_expectation(domain: crate::native_registry::ArgDomain) -> &'static str {
    use crate::native_registry::ArgDomain;
    match domain {
        ArgDomain::Number => "a number",
        ArgDomain::NumberOrTensor => "a number or tensor",
        ArgDomain::Roundable => "a finite number, symbolic expression, or numeric container",
        ArgDomain::Int => "`int`",
        ArgDomain::TensorLike => "a tensor, numeric list, or number",
        ArgDomain::Shape => "an exact int or list of ints",
        ArgDomain::NumericIterable => "an iterable of numbers",
        ArgDomain::ComplexNumericIterable => "an iterable of real or complex numbers",
        ArgDomain::ExactIntIterable => "a list or tuple of exact integers",
        ArgDomain::Text => "`str`",
        ArgDomain::StrictText => "`str`",
        ArgDomain::List => "`list`",
        ArgDomain::Callable => "a callable",
        ArgDomain::FiniteSet => "`FiniteSet`",
        ArgDomain::FiniteSetFamily => "an iterable of `FiniteSet` values",
        ArgDomain::TruthOrBool => "`bool` or `Truth`",
        ArgDomain::DenseRealMatrix => "a finite nonempty rank-2 dense-real matrix",
        ArgDomain::DenseMatrix => "a finite nonempty rank-2 dense real or complex matrix",
        ArgDomain::SparseMatrix => "a sparse matrix built by `sparse(...)`",
        ArgDomain::Any => "any value",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(source: &str) -> Vec<String> {
        let module = sema_core::parser::parse(source).unwrap();
        check(&[&module])
            .into_iter()
            .flatten()
            .map(|(_, message)| message)
            .collect()
    }

    #[test]
    fn scoped_filesystem_effects_use_segment_containment() {
        assert!(messages(
            "def child() -> None !{fs.read(\".\")}:\n    pass\n\ndef main() -> None !{fs.read(\"**\")}:\n    child()\n"
        )
        .is_empty());
        let findings = messages(
            "def child() -> None !{fs.read(\"data-adjacent/value.txt\")}:\n    pass\n\ndef main() -> None !{fs.read(\"data/**\")}:\n    child()\n"
        );
        assert!(findings
            .iter()
            .any(|message| message.contains("requires undeclared effect")));
    }

    #[test]
    fn declared_function_shadows_constructor_like_builtin() {
        assert!(messages(
            "import math\n\ndef signal() -> Tensor !{}:\n    return tensor([1.0, 2.0])\n\ndef main() -> any !{}:\n    values = signal()\n    return math.exp(values)\n"
        )
        .is_empty());
    }

    #[test]
    fn user_operator_signatures_drive_return_types_and_effects() {
        let valid = "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\noperator +(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book\n\ndef merge(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book + paper\n";
        assert!(messages(valid).is_empty(), "{:?}", messages(valid));

        let findings = messages(
            "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\noperator +(book: Book, paper: Paper) -> Book !{model.invoke}:\n    return book\n\ndef merge(book: Book, paper: Paper) -> Book !{}:\n    return book + paper\n",
        );
        assert!(
            findings.iter().any(|message| {
                message.contains("call to `operator+` requires undeclared effect(s) `model.invoke`")
            }),
            "{findings:?}"
        );

        let simulated = "struct Book:\n    title: str\n\nstruct Paper:\n    title: str\n\nsimulate operator +(book: Book, paper: Paper) -> Book !{model.invoke} by library_editor:\n    sem \"merge the paper into the book\"\n    require true\n\ndef write_book(path: str, book: Book) -> None !{fs.write}:\n    return None\n\ndef integrate(book: Book, paper: Paper) -> Book !{model.invoke, fs.write}:\n    result = book\n    if true:\n        result = book + paper\n    write_book(\"book.json\", result)\n    return result\n";
        assert!(messages(simulated).is_empty(), "{:?}", messages(simulated));
    }

    #[test]
    fn sequence_repeat_and_tensor_scalar_arithmetic_preserve_container_types() {
        assert!(messages(
            "def normalize(values: list[f64]) -> Tensor !{}:\n    result = tensor(values)\n    return result / 2.0\n\ndef main(size: int) -> Tensor !{}:\n    values = [0.0] * size\n    return normalize(values)\n"
        )
        .is_empty());
    }

    #[test]
    fn tensor_to_concrete_list_annotations_follow_runtime_materialization() {
        assert!(messages(
            "def consume(values: list[f64]) -> list[f64] !{}:\n    return values\n\ndef produce() -> list[f64] !{}:\n    values = tensor([1.0, 2.0])\n    return consume(values)\n"
        )
        .is_empty());
        let source = "def bad() -> list[f64] !{}:\n    return tensor([[1.0]])\n";
        assert!(
            messages(source)
                .iter()
                .any(|message| message.contains("function's return type is `list[float]`")),
            "{source}"
        );
    }

    /// The type the checker infers for `expression`, read back out of the
    /// mismatch it reports against a deliberately wrong `str` return.
    fn inferred_type(binding: &str, expression: &str) -> String {
        let source =
            format!("import math\n\ndef probe() -> str !{{}}:\n    t = {binding}\n    return {expression}\n");
        let findings = messages(&source);
        let [message] = findings.as_slice() else {
            panic!("expected one finding for `{expression}`, got {findings:?}");
        };
        message
            .split('`')
            .nth(1)
            .unwrap_or_else(|| panic!("no inferred type in `{message}`"))
            .to_string()
    }

    /// Free-function, `math.` and receiver spellings of a tensor reduction all
    /// go through one rule, so they cannot drift apart again. The expectations
    /// are the measured runtime results: for a 2x3 `m`, `sum(m)` is the scalar
    /// `21.0`, `sum(m, axis=0)` is `Tensor[3]`, `sum(m, keepdims=true)` is
    /// `Tensor[1, 1]`, and `sum(m, axis=0, keepdims=true)` is `Tensor[1, 3]`.
    /// Every spelling is pinned to that one expectation, which is what keeps
    /// them pinned to each other.
    #[test]
    fn tensor_reductions_type_the_same_through_every_spelling() {
        const FLOAT_RANK1: &str = "tensor([1.0, 2.0])";
        const FLOAT_RANK2: &str = "tensor([[1.0, 2.0], [3.0, 4.0]])";
        const BOOL_RANK1: &str = "tensor([true, false])";
        const BOOL_RANK2: &str = "tensor([[true, false], [false, true]])";
        let families = [
            (
                &["sum", "mean", "prod", "min", "max"][..],
                "float",
                FLOAT_RANK1,
                FLOAT_RANK2,
            ),
            (&["argmin", "argmax"][..], "int", FLOAT_RANK1, FLOAT_RANK2),
            (&["all", "any"][..], "bool", BOOL_RANK1, BOOL_RANK2),
        ];
        for (members, element, rank1, rank2) in families {
            for member in members {
                // `math.sum`/`math.mean` are the same registry rows as the free
                // builtins, so they answer identically wherever they exist.
                let namespaced = crate::native_registry::math_member(member).is_some();
                for (binding, rank) in [(rank1, 1usize), (rank2, 2)] {
                    let cases = [
                        ("", element.to_string()),
                        ("axis=0", format!("tensor[{element}, rank={}]", rank - 1)),
                        ("keepdims=true", format!("tensor[{element}, rank={rank}]")),
                        (
                            "axis=0, keepdims=true",
                            format!("tensor[{element}, rank={rank}]"),
                        ),
                    ];
                    for (kwargs, expected) in cases {
                        let arguments = if kwargs.is_empty() {
                            String::from("t")
                        } else {
                            format!("t, {kwargs}")
                        };
                        let mut spellings = vec![
                            format!("{member}({arguments})"),
                            format!("t.{member}({kwargs})"),
                        ];
                        if namespaced {
                            spellings.push(format!("math.{member}({arguments})"));
                        }
                        for spelling in &spellings {
                            assert_eq!(
                                inferred_type(binding, spelling),
                                expected,
                                "`{spelling}` over rank-{rank}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// `product` is the spelled-out receiver alias of `prod`, and the runtime
    /// only reduces along an axis for a real `axis` and a true `keepdims`:
    /// `sum(m, axis=None)` and `sum(m, keepdims=false)` both stay scalar. The
    /// two keywords are independent, so `axis=None` with `keepdims=true` still
    /// preserves rank — the runtime answers `Tensor[1, 1]` for a 2x3 `m`, a
    /// rank-2 tensor of one element, not a scalar.
    #[test]
    fn tensor_reduction_aliases_and_inert_keywords_stay_scalar() {
        const RANK2: &str = "tensor([[1.0, 2.0], [3.0, 4.0]])";
        for expression in [
            "t.product()",
            "sum(t, axis=None)",
            "sum(t, keepdims=false)",
            "t.sum(axis=None)",
            "t.sum(keepdims=false)",
            "math.sum(t, axis=None)",
        ] {
            assert_eq!(inferred_type(RANK2, expression), "float", "{expression}");
        }
        assert_eq!(
            inferred_type(RANK2, "t.product(axis=0)"),
            "tensor[float, rank=1]"
        );
        for (expression, expected) in [
            ("sum(t, axis=None, keepdims=true)", "tensor[float, rank=2]"),
            ("t.sum(axis=None, keepdims=true)", "tensor[float, rank=2]"),
            (
                "math.sum(t, axis=None, keepdims=true)",
                "tensor[float, rank=2]",
            ),
            ("sum(t, axis=None, keepdims=false)", "float"),
        ] {
            assert_eq!(inferred_type(RANK2, expression), expected, "{expression}");
        }
    }

    /// Free reductions with otherwise-admitted scalar overloads conservatively
    /// stop scalar narrowing. Bound Tensor signatures reject excess args.
    #[test]
    fn tensor_reductions_reject_known_invalid_arity_without_false_scalar_narrowing() {
        let prefix =
            "def probe() -> str !{}:\n    t = tensor([1.0, 2.0])\n    u = tensor([3.0, 4.0])\n";
        for expression in ["min(t, u)", "sum(t, 1.0)"] {
            assert!(messages(&format!("{prefix}    return {expression}\n")).is_empty());
        }
        for (expression, expected) in [
            ("t.min(u)", "`Tensor.min` expects no arguments"),
            ("t.sum(1.0)", "`Tensor.sum` expects no arguments"),
        ] {
            let findings = messages(&format!("{prefix}    return {expression}\n"));
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "{expression}: {findings:?}"
            );
            assert!(
                !findings
                    .iter()
                    .any(|message| message.contains("returns `float`")),
                "{expression}: {findings:?}"
            );
        }
    }

    #[test]
    fn rational_constructor_and_annotations_are_checked() {
        assert!(messages("def f() -> QQ !{}:\n    a = QQ(0.1)\n    return QQ(1, 2)\n").is_empty());

        let constructor_messages = messages(
            "def bad() -> QQ !{}:\n    x = QQ()\n    y = Rational(1.0, 2)\n    z = rational(\"1/2\")\n    return \"not rational\"\n",
        );
        assert!(constructor_messages.iter().any(|message| message
            .contains("`QQ` expects one or two arguments, got 0 positional arguments")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("expects `int`, got `float`")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("expects a number, got `str`")));
        assert!(constructor_messages
            .iter()
            .any(|message| message.contains("return type is `rational`")));

        let annotation_messages = messages(
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef wrong() -> QQ !{}:\n    return 0.5\n\ndef main() -> QQ !{}:\n    return identity(0.5)\n",
        );
        assert!(annotation_messages.iter().any(|message| {
            message.contains("argument 1 of `identity` expects `rational`, got `float`")
        }));
        assert!(annotation_messages.iter().any(|message| {
            message.contains("returns `float` but the function's return type is `rational`")
        }));
        assert!(messages(
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> QQ !{}:\n    return identity(1)\n"
        )
        .is_empty());
    }

    #[test]
    fn expect_bind_unwraps_result_success_type() {
        assert!(messages(
            "def load() -> Result[list[int], ContractViolation] !{}:\n    return Ok([1, 2])\n\ndef consume(values: list[int]) -> int !{}:\n    return len(values)\n\ndef main() -> int !{}:\n    expect values = load():\n        return consume(values)\n    except ContractViolation as error:\n        return 0\n"
        )
        .is_empty());
    }

    #[test]
    fn keyword_arguments_are_resolved_by_name_and_type() {
        let prefix = "def identity(value: QQ) -> QQ !{}:\n    return value\n\n";
        let findings = messages(&format!(
            "{prefix}def main() -> any !{{}}:\n    a = identity(value=0.5)\n    b = identity(typo=QQ(1, 2))\n    c = identity(QQ(1, 2), value=QQ(1, 3))\n    return None\n"
        ));
        for expected in [
            "argument `value` of `identity` expects `rational`, got `float`",
            "`identity` has no keyword parameter `typo`",
            "`identity` got multiple values for argument `value`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        let duplicate = sema_core::parser::parse(&format!(
            "{prefix}def main() -> any !{{}}:\n    return identity(value=QQ(1, 2), value=QQ(1, 3))\n"
        )).unwrap_err();
        assert_eq!(duplicate.message, "duplicate keyword argument `value`");
    }

    #[test]
    fn modular_domain_constructors_are_checked_from_registry_metadata() {
        assert!(
            messages("def main() -> any !{}:\n    return [modint(1, 7), Modular(-3, 7)]\n")
                .is_empty()
        );

        let findings = messages(
            "def main() -> any !{}:\n    a = modint(1)\n    b = Modular(1, 7, 9)\n    c = modint(1, modulus=7)\n    d = Modular(value=1, modulus=7)\n    return Modular(\"1\", 7)\n",
        );
        for expected in [
            "`modint` expects exactly two arguments, got 1 positional arguments — signature: `modint(value, modulus) -> modint`",
            "`Modular` expects exactly two arguments, got 3 positional arguments — signature: `Modular(value, modulus) -> modint`",
            "`modint` does not accept keyword `modulus`",
            "`Modular` does not accept keyword `value`",
            "argument 1 of `Modular` expects `int`, got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn unit_metadata_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "def main() -> any !{}:\n    return [dimension(\"m\"), dimension_check(\"J\", \"N*m\"), unit_prefix(\"k\"), physical_constant(\"c\")]\n"
        )
        .is_empty());

        let findings = messages(
            "def main() -> any !{}:\n    a = base_units(1)\n    b = dimension_check(\"m\")\n    c = unit_prefix(1)\n    d = physical_constant(1)\n    return simplify_unit(value=\"m\")\n",
        );
        for expected in [
            "`base_units` expects no arguments, got 1",
            "`dimension_check` expects exactly two arguments, got 1",
            "argument 1 of `unit_prefix` expects `str`, got `int`",
            "argument 1 of `physical_constant` expects `str`, got `int`",
            "`simplify_unit` does not accept keyword `value`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_math_calls_are_checked_against_the_registry() {
        let findings = messages(
            "import math\n\ndef main() -> any !{}:\n    a = math.tna(1.0)\n    b = math.atan2(1.0)\n    c = math.sqrt(4.0, precision=8)\n    d = math.pi()\n    e = math.factorial(\"five\")\n    return a\n",
        );
        for expected in [
            "`math` has no member `tna` — did you mean `math.tan`?",
            "`math.atan2` expects exactly two arguments, got 1 positional arguments — signature: `math.atan2(y, x) -> float | Tensor`",
            "`math.sqrt` does not accept keyword `precision`",
            "`math.pi` is a constant, not a function",
            "argument 1 of `math.factorial` expects `int`, got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_math_checking_is_conservative() {
        // No `import math` -> the member checks stay silent.
        assert!(messages("def main() -> any !{}:\n    return math.tna(1.0)\n").is_empty());
        // A rebound `math` local suppresses checks in that function only.
        assert!(messages(
            "import math\n\ndef main() -> any !{}:\n    math = 3\n    return math.tna(1.0)\n"
        )
        .is_empty());
        // ... while a sibling function in the same module keeps its checks.
        let sibling = messages(
            "import math\n\ndef rebinding() -> any !{}:\n    math = 3\n    return math\n\ndef main() -> any !{}:\n    return math.tna(1.0)\n",
        );
        assert!(
            sibling
                .iter()
                .any(|m| m.contains("`math` has no member `tna`")),
            "{sibling:?}"
        );
        // Valid calls, constant reads, and variadic/optional arities pass.
        assert!(messages(
            "import math\n\ndef main() -> any !{}:\n    a = math.sqrt(2.0)\n    b = math.atan2(1.0, 2.0)\n    c = math.log(8.0, 2.0)\n    d = math.gcd(12, 18, 30)\n    e = math.perm(5)\n    f = math.sum([1, 2], start=3)\n    g = math.pi\n    return math.mean([1.0, g, a, b, c, d, e, f])\n"
        )
        .is_empty());
        // Equation-only operators get a targeted fix-it.
        let equation =
            messages("import math\n\ndef main() -> any !{}:\n    return math.jacobian([1.0])\n");
        assert!(
            equation
                .iter()
                .any(|message| message.contains("equation-block operator")),
            "{equation:?}"
        );
    }

    #[test]
    fn native_lean_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check(\"theorem t : True := True.intro\")\n"
        )
        .is_empty());
        assert!(messages(
            "import lean\n\ndef main(value: any) -> bool !{}:\n    return lean.is_verified(value)\n"
        )
        .is_empty());
        let findings = messages(
            "import lean\n\ndef main() -> any !{proc.run}:\n    a = lean.chek(\"x\")\n    b = lean.check()\n    c = lean.check(1)\n    return a\n",
        );
        for expected in [
            "`lean` has no member `chek`",
            "`lean.check` expects exactly one argument, got 0",
            "argument 1 of `lean.check` expects `str`, got `int`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages("def main() -> any !{}:\n    return lean.check(\"x\")\n").is_empty());
        assert!(messages(
            "import lean\n\ndef main(lean: any) -> any !{}:\n    return lean.check(\"x\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_smt_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import smt\n\ndef main() -> any !{proc.run}:\n    external = smt.check(\"x < 2\", \"QF_LIA\")\n    proof = smt.prove(\"x = x\", \"QF_LIA\")\n    return smt.verify(\"x = x\", proof.proof_object)\n"
        )
        .is_empty());
        let findings = messages(
            "import smt\n\ndef main() -> any !{}:\n    a = smt.prove(1, \"QF_LIA\")\n    b = smt.solve(\"x < 2\")\n    c = smt.check(1, \"QF_LIA\")\n    d = smt.check(\"x < 2\", \"QF_LIA\")\n    e = smt.verify(\"x = x\")\n    return a\n",
        );
        for expected in [
            "argument 1 of `smt.prove` expects `str`, got `int`",
            "`smt.solve` expects exactly two arguments, got 1",
            "argument 1 of `smt.check` expects `str`, got `int`",
            "call to `smt.check` requires undeclared effect(s) `proc.run`",
            "`smt.verify` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages(
            "import smt\n\ndef main(smt: any) -> any !{}:\n    return smt.check(\"x\", \"QF_LIA\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_latex_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import latex\n\ndef main() -> any !{}:\n    block = latex.render(\"\\\\frac{1}{2}\")\n    return block + latex.of(42)\n"
        )
        .is_empty());
        let findings = messages(
            "import latex\n\ndef main() -> any !{}:\n    a = latex.rendr(\"x\")\n    b = latex.render()\n    c = latex.render(1)\n    d = latex.render(\"x\", pretty=true)\n    e = latex.of()\n    return a\n",
        );
        for expected in [
            "`latex` has no member `rendr`",
            "`latex.render` expects exactly one argument, got 0",
            "argument 1 of `latex.render` expects `str`, got `int`",
            "`latex.render` does not accept keyword `pretty`",
            "`latex.of` expects exactly one argument, got 0",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
        assert!(messages("def main() -> any !{}:\n    return latex.render(\"x\")\n").is_empty());
        assert!(messages(
            "import latex\n\ndef main(latex: any) -> any !{}:\n    return latex.render(\"x\")\n"
        )
        .is_empty());
    }

    #[test]
    fn native_python_calls_are_checked_against_the_registry() {
        assert!(messages(
            "import python\n\ndef main() -> any !{ffi.call}:\n    return python.call(\"builtins\", \"dict\", [], alpha=1, beta=\"two\")\n"
        )
        .is_empty());

        let findings = messages(
            "import python\n\ndef main() -> any !{ffi.call}:\n    a = python.missing(1)\n    b = python.import()\n    c = python.import(\"builtins\", other=1)\n    d = python.call(\"builtins\", \"len\", 7)\n    return a\n",
        );
        for expected in [
            "`python` has no member `missing`",
            "`python.import` expects exactly one argument, got 0",
            "`python.import` does not accept keyword `other`",
            "argument 3 of `python.call` expects `list`, got `int`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn native_python_checking_is_conservative_when_unimported_or_shadowed() {
        assert!(messages("def main() -> any !{}:\n    return python.missing(1)\n").is_empty());
        assert!(messages(
            "import python\n\ndef main(python: any) -> any !{}:\n    return python.missing(1)\n"
        )
        .is_empty());
        assert!(messages(
            "import python\n\ndef main() -> any !{}:\n    python = 3\n    return python.missing(1)\n"
        )
        .is_empty());

        let sibling = messages(
            "import python\n\ndef rebound(python: any) -> any !{}:\n    return python.missing(1)\n\ndef main() -> any !{}:\n    return python.missing(1)\n",
        );
        assert!(
            sibling
                .iter()
                .any(|message| message.contains("`python` has no member `missing`")),
            "{sibling:?}"
        );
    }

    #[test]
    fn equation_ode_calls_are_checked_from_registry_metadata() {
        let valid = "equation rhs(t, y) -> any:\n    return [0 - y[0]]\n\nequation rhs_parameterized(t, y, rate) -> any:\n    return [rate * y[0]]\n\nequation solve() -> any:\n    a := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")\n    return ode(rhs_parameterized, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [-1.0], \"rk45\")\n";
        assert!(messages(valid).is_empty());

        let findings = messages(
            "equation bad() -> any:\n    a := ode(3, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")\n    b := ode(rhs, 0.0, [true], 1.0, 1e-9, 1e-12, true, [], \"rk45\")\n    c := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [true], \"rk45\")\n    d := ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], 45)\n    return ode(rhs, 0.0)\n",
        );
        for expected in [
            "argument 1 of `ode` expects callable, got `int`",
            "argument 3 of `ode` expects iterable[number], got `list`",
            "argument 7 of `ode` expects int, got `bool`",
            "argument 8 of `ode` expects iterable[number], got `list`",
            "argument 9 of `ode` expects str, got `int`",
            "`ode` expects exactly 9 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_dae_and_pde_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0]]\n\nequation good() -> any:\n    return (dae(residual, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\"), poisson([2.0], 0.0, 1.0, 0.0, 0.0), heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, 2, 0.0, 0.0), wave_equation([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1.0, 0.5, 0.01, 2, 0.0, 0.0))\n"
        )
        .is_empty());
        let findings = messages(
            "equation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0]]\n\nequation bad() -> any:\n    a := dae(1, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\")\n    b := dae(residual, 0.0, [1.0], false, 1.0, 0.00001, 0.00000001, 10000, [], \"backward_euler\")\n    c := dae(residual, 0.0, [1.0], [-1.0], 1.0, 0.00001, 0.00000001, false, [], 1)\n    d := poisson(false, 0.0, 1.0, 0.0, 0.0)\n    e := heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, false, 0.0, 0.0)\n    f := wave_equation([0.0, 1.0, 0.0], false, 1.0, 0.5, 0.01, 2, 0.0, 0.0)\n    return poisson([1.0])\n",
        );
        for expected in [
            "argument 1 of `dae` expects callable, got `int`",
            "argument 4 of `dae` expects iterable[number], got `bool`",
            "argument 8 of `dae` expects int, got `bool`",
            "argument 10 of `dae` expects str, got `int`",
            "argument 1 of `poisson` expects iterable[number], got `bool`",
            "argument 5 of `heat_equation` expects int, got `bool`",
            "argument 2 of `wave_equation` expects iterable[number], got `bool`",
            "`poisson` expects exactly 5 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_geometry_and_topology_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation scalar_field(point) -> any:\n    return point[0]^2\n\nequation vector_field(point) -> any:\n    return [point[0], point[1], point[2]]\n\nequation good() -> any:\n    return (distance([0.0, 0.0], [3.0, 4.0]), field.gradient(scalar_field, [1.0], 0.0001), curl(vector_field, [1.0, 2.0, 3.0], 0.0001), volume([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]), sphere.distance([1.0, 0.0], [0.0, 1.0], 1.0), betti_numbers([[0, 1], [1, 2], [0, 2]]), simplicial_topology([[0, 1, 2]]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation scalar_field(point) -> any:\n    return point[0]^2\n\nequation bad() -> any:\n    a := distance(1, [1.0])\n    b := geodesic([1.0, 0.0], [0.0, 1.0], 1.0, false)\n    c := coordinate_transform(false, [1.0], [0.0])\n    d := field.gradient(1, [1.0], 0.0001)\n    e := curl(scalar_field, [1.0, 2.0, 3.0], [])\n    f := volume(false)\n    g := sphere.distance([1.0, 0.0], [0.0, 1.0], false)\n    h := betti_numbers(false)\n    return distance([1.0])\n",
        );
        for expected in [
            "argument 1 of `distance` expects iterable[number], got `int`",
            "argument 4 of `geodesic` expects int, got `bool`",
            "argument 1 of `coordinate_transform` expects Matrix[float], got `bool`",
            "argument 1 of `field.gradient` expects callable, got `int`",
            "argument 3 of `curl` expects number, got `list`",
            "argument 1 of `volume` expects Matrix[float], got `bool`",
            "argument 3 of `sphere.distance` expects number, got `bool`",
            "argument 1 of `betti_numbers` expects list, got `bool`",
            "`distance` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_discrete_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation update(state) -> any:\n    return [state[0] + 1.0]\n\nequation good() -> any:\n    return (finite_difference([1, 4, 9], 1), recurrence([0, 1], [1, 1], 8), combinations([1, 2, 3], 2), shortest_path([[0.0, 1.0], [0.0, 0.0]], 0, 1), graph_laplacian([[0.0, 1.0], [1.0, 0.0]]), orbit(update, [0.0], 2))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := finite_difference(false, 1)\n    b := combinations([1, 2], false)\n    c := shortest_path(false, 0, 1)\n    d := max_flow([[0.0]], false, 0)\n    e := orbit(1, [0.0], 1)\n    f := graph_laplacian(false)\n    return recurrence([0], [1])\n",
        );
        for expected in [
            "argument 1 of `finite_difference` expects list[int] | tuple[int], got `bool`",
            "argument 2 of `combinations` expects int, got `bool`",
            "argument 1 of `shortest_path` expects Matrix[float], got `bool`",
            "argument 2 of `max_flow` expects int, got `bool`",
            "argument 1 of `orbit` expects callable, got `int`",
            "argument 1 of `graph_laplacian` expects Matrix[float], got `bool`",
            "`recurrence` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_constraint_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (csp([[0, 1]], [], 4), solve_constraints([[0, 1]], [], 4), sat([[0, 1]], []))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := csp(false, [], 4)\n    b := solve_constraints([], false, 4)\n    c := csp([], [], false)\n    d := sat([], false)\n    return sat([])\n",
        );
        for expected in [
            "argument 1 of `csp` expects list, got `bool`",
            "argument 2 of `solve_constraints` expects list, got `bool`",
            "argument 3 of `csp` expects int, got `bool`",
            "argument 2 of `sat` expects list, got `bool`",
            "`sat` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_category_type_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    category := [2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]]\n    return (category_validate(category), category_compose(category, 1, 2), category_hom(category, 0, 1), category_isomorphisms(category), functor_validate(category, category, [0, 1], [0, 1, 2]), natural_transformation_validate(category, category, [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [0, 1]), stlc_type([\"lam\", \"Nat\", [\"var\", 0]], []), stlc_check([\"nat\", 1], [], \"Nat\"), stlc_normalize([\"nat\", 1], 0), stlc_definitional_equal([\"nat\", 1], [\"nat\", 1], 0))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := category_validate(false)\n    b := category_compose([], false, 0)\n    c := functor_validate([], [], false, [])\n    d := stlc_type(false, [])\n    e := stlc_check([], false, \"Nat\")\n    f := stlc_normalize([], false)\n    return stlc_definitional_equal([], [])\n",
        );
        for expected in [
            "argument 1 of `category_validate` expects list, got `bool`",
            "argument 2 of `category_compose` expects int, got `bool`",
            "argument 3 of `functor_validate` expects list[int] | tuple[int], got `bool`",
            "argument 1 of `stlc_type` expects list, got `bool`",
            "argument 2 of `stlc_check` expects list, got `bool`",
            "argument 2 of `stlc_normalize` expects int, got `bool`",
            "`stlc_definitional_equal` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_lp_calls_are_checked_from_registry_metadata() {
        let valid = "equation solve() -> any:\n    return linear_program([3.0, 2.0], [[1.0, 1.0]], [4.0])\n";
        assert!(messages(valid).is_empty());

        let findings = messages(
            "equation bad() -> any:\n    a := linear_program([true], [[1.0]], [1.0])\n    b := lp([1.0], [[1.0]], \"bad\")\n    c := lp([1.0], [[1.0]], [1.0], false)\n    return linear_program([1.0])\n",
        );
        for expected in [
            "argument 1 of `linear_program` expects iterable[number], got `list`",
            "argument 3 of `lp` expects iterable[number], got `str`",
            "argument 4 of `lp` expects int, got `bool`",
            "`linear_program` expects 3 to 4 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_qp_nlp_mip_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation objective(point) -> any:\n    return point[0]^2\n\nequation good() -> any:\n    return (quadratic_program([[2]], [-4], [[1]], [3]), qp([[2]], [-4], [[1]], [3]), nonlinear_program(objective, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\"), nlp(objective, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\"), mixed_integer_program([1], [[1]], [2.5], [0]), mip([1], [[1]], [2.5], [0]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := quadratic_program([[2]], false, [[1]], [3])\n    b := qp([[2]], [-4], [[1]], false)\n    c := qp([[2]], [-4], [[1]], [3], false)\n    d := nonlinear_program(1, [0], [-2], [2], 100, 0.000001, \"projected_gradient_fd\")\n    e := nlp(1, [false], [-2], [2], 100, 0.000001, \"projected_gradient_fd\")\n    f := nlp(1, [0], [-2], false, 100, 0.000001, \"projected_gradient_fd\")\n    g := nlp(1, [0], [-2], [2], false, [], 1)\n    h := mixed_integer_program(false, [[1]], [2.5], [0])\n    i := mip([1], [[1]], [2.5], [false])\n    j := mip([1], [[1]], [2.5], [0], false)\n    return quadratic_program([[2]])\n",
        );
        for expected in [
            "argument 2 of `quadratic_program` expects iterable[number], got `bool`",
            "argument 4 of `qp` expects iterable[number], got `bool`",
            "argument 5 of `qp` expects int, got `bool`",
            "argument 1 of `nonlinear_program` expects callable, got `int`",
            "argument 2 of `nlp` expects iterable[number], got `list`",
            "argument 4 of `nlp` expects iterable[number], got `bool`",
            "argument 5 of `nlp` expects int, got `bool`",
            "argument 6 of `nlp` expects number, got `list`",
            "argument 7 of `nlp` expects str, got `int`",
            "argument 1 of `mixed_integer_program` expects iterable[number], got `bool`",
            "argument 4 of `mip` expects list[int] | tuple[int], got `list`",
            "argument 5 of `mip` expects int, got `bool`",
            "`quadratic_program` expects 4 to 5 arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_linalg_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(x: any, a: any, b: any) -> any:\n    return (svd([[-x, 1 / 2], [a + b, 2.0]]), rank([[1e-12]]), det([[-1.0]]), pinv([[1.0]]), cond([[2.0]]), lstsq([[1.0]], [b]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := svd([])\n    b := rank([1.0, 2.0])\n    c := inv([[true]])\n    d := qr([[1.0], [2.0, 3.0]])\n    e := pinv([[true]])\n    f := cond([1.0])\n    g := lstsq([[1.0]], true)\n    return svd([[1.0]], [[2.0]])\n",
        );
        for expected in [
            "argument 1 of `svd` expects Matrix[float | complex], got `list`",
            "argument 1 of `rank` expects Matrix[float | complex], got `list`",
            "argument 1 of `inv` expects Matrix[float | complex], got `list`",
            "argument 1 of `qr` expects Matrix[float | complex], got `list`",
            "argument 1 of `pinv` expects Matrix[float | complex], got `list`",
            "argument 1 of `cond` expects Matrix[float | complex], got `list`",
            "argument 2 of `lstsq` expects iterable[number | complex], got `bool`",
            "`svd` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_complex_decompositions_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(a: any, b: any) -> any:\n    return (det(a), trace(a), inv(a), qr(a), lu(a), cholesky(a), svd(a), eigh(a), rank(a), pinv(a), cond(a), lstsq(a, b), matrix_exp(a), matrix_sqrt(a), matrix_log(a))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := lu([1.0])\n    b := cholesky(true)\n    c := eigh([[1.0]], [[2.0]])\n    d := matrix_exp(\"bad\")\n    e := matrix_sqrt([])\n    return matrix_log([[true]])\n",
        );
        for expected in [
            "argument 1 of `lu` expects Matrix[float | complex], got `list`",
            "argument 1 of `cholesky` expects Matrix[float | complex], got `bool`",
            "`eigh` expects exactly one argument, got 2",
            "argument 1 of `matrix_exp` expects Matrix[float | complex], got `str`",
            "argument 1 of `matrix_sqrt` expects Matrix[float | complex], got `list`",
            "argument 1 of `matrix_log` expects Matrix[float | complex], got `list`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_sparse_and_complex_linalg_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good(a: any, x: any) -> any:\n    s := sparse(2, 2, [0, 1], [0, 1], [1.0, 2.0])\n    return (sparse.matmul(s, x), sparse.solve(s, [1.0, 2.0]), matmul(a, [[1.0]]), matvec([[1.0]], x))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := sparse(2, 2, [0], [0])\n    b := sparse(true, 2, [0], [0], [1.0])\n    c := sparse.matmul([[1.0]], [1.0])\n    d := sparse.solve(sparse(1, 1, [0], [0], [2.0]))\n    e := matmul([[1.0]])\n    return matvec([1.0], [[true]], 3)\n",
        );
        for expected in [
            "`sparse` expects exactly 5 arguments, got 4",
            "argument 1 of `sparse` expects int, got `bool`",
            "argument 1 of `sparse.matmul` expects SparseMatrix, got `list`",
            "`sparse.solve` expects exactly two arguments, got 1",
            "`matmul` expects exactly two arguments, got 1",
            "`matvec` expects exactly two arguments, got 3",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_number_theory_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (next_prime(100), prev_prime(100), totient(36), divisors(36), divisor_count(360), mobius(30), mod_inverse(-3, 11), crt([3, 5], [2, 3]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := mod_inverse(true, 11)\n    b := crt([3], \"bad\")\n    c := totient(false)\n    d := divisors(12, 24)\n    e := next_prime(false)\n    f := divisor_count(12, 24)\n    return chinese_remainder([3])\n",
        );
        for expected in [
            "argument 1 of `mod_inverse` expects int, got `bool`",
            "argument 2 of `crt` expects list[int] | tuple[int], got `str`",
            "argument 1 of `totient` expects int, got `bool`",
            "`divisors` expects exactly one argument, got 2",
            "argument 1 of `next_prime` expects int, got `bool`",
            "`divisor_count` expects exactly one argument, got 2",
            "`chinese_remainder` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_prime_counting_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (prime_nth(25), prime(1), prime_count(100), primepi(541))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := prime_nth(true)\n    b := prime(1, 2)\n    c := prime_count([100])\n    return primepi()\n",
        );
        for expected in [
            "argument 1 of `prime_nth` expects int, got `bool`",
            "`prime` expects exactly one argument, got 2",
            "argument 1 of `prime_count` expects int, got `list`",
            "`primepi` expects exactly one argument, got 0",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_interpolation_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (interpolate([0, 1, 2], [1, 3, 7], 1 / 2), polynomial_interpolate([0.0, 1.0], [1.0, 3.0]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := interpolate(true, [1, 3], 2)\n    b := interpolate([0, 1], [1, 3], [2])\n    c := interpolate([0, 1], [1, 3])\n    return polynomial_interpolate([0, 1], \"bad\")\n",
        );
        for expected in [
            "argument 1 of `interpolate` expects iterable[number], got `bool`",
            "argument 3 of `interpolate` expects number, got `list`",
            "`interpolate` expects exactly 3 arguments, got 2",
            "argument 2 of `polynomial_interpolate` expects iterable[number], got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_statistics_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (expectation([1, 2]), variance([1, 2]), covariance([1, 2], [2, 4]), correlation([1, 2], [2, 4]), entropy([0.25, 0.75]), kl_divergence([0.25, 0.75], [0.5, 0.5]), JS([0.25, 0.75], [0.5, 0.5]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := mean(true)\n    b := covariance([1, 2])\n    c := entropy([[1]])\n    return js_divergence([0.5, 0.5], \"bad\")\n",
        );
        for expected in [
            "argument 1 of `mean` expects iterable[number], got `bool`",
            "`covariance` expects exactly two arguments, got 1",
            "argument 1 of `entropy` expects iterable[number], got `list`",
            "argument 2 of `js_divergence` expects iterable[number], got `str`",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_rounding_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (floor(7 / 2), ceil(-7 / 2), round([3 / 2, 5 / 2]), trunc((\"x\", -7 / 2)), fract(\"x\"))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := floor(true)\n    b := ceil([1, false])\n    c := round(∞)\n    d := trunc({1, 2})\n    return fract(1, 2)\n",
        );
        for expected in [
            "argument 1 of `floor` expects number | symbolic | numeric container, got `bool`",
            "argument 1 of `ceil` expects number | symbolic | numeric container, got `list`",
            "argument 1 of `round` expects number | symbolic | numeric container, got `number`",
            "argument 1 of `trunc` expects number | symbolic | numeric container, got `set`",
            "`fract` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_convolution_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (convolution([1, 2], [3, 4]), convolve((1, 2), (3, 4)))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := convolution([true], [1])\n    b := convolve([[1]], [1])\n    return convolution([1])\n",
        );
        for expected in [
            "argument 1 of `convolution` expects iterable[number], got `list`",
            "argument 1 of `convolve` expects iterable[number], got `list`",
            "`convolution` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_cross_correlation_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (cross_correlation([1, 2], [3, 4]), correlate((1, 2), (3, 4)))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := cross_correlation([true], [1])\n    b := correlate([[1]], [1])\n    return cross_correlation([1])\n",
        );
        for expected in [
            "argument 1 of `cross_correlation` expects iterable[number], got `list`",
            "argument 1 of `correlate` expects iterable[number], got `list`",
            "`cross_correlation` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_transform_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (dft([1, 0]), FFT((1, 0)), IFFT(fft([1, 2])), autocorrelation([1, 2]), stft([1, 2, 3, 4], 2, 1), wavelet([1, 1, -1, -1], 2), hilbert_transform([1, 0, -1, 0]), radon_transform([[1, 0], [0, 1]], [0, 1]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := dft([true])\n    b := fft([[1]])\n    c := stft([1, 2], false, 1)\n    d := wavelet([1, 2], false)\n    e := radon_transform([[true]], [0])\n    return hilbert_transform([1], 2)\n",
        );
        for expected in [
            "argument 1 of `dft` expects iterable[number | complex], got `list`",
            "argument 1 of `fft` expects iterable[number | complex], got `list`",
            "argument 2 of `stft` expects int, got `bool`",
            "argument 2 of `wavelet` expects int, got `bool`",
            "argument 1 of `radon_transform` expects Matrix[float], got `list`",
            "`hilbert_transform` expects exactly one argument, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_normal_functions_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (normal_pdf(0, 0, 1), normal_logpdf(0, 0, 1), normal_cdf(0, 0, 1), normal_sf(0, 0, 1), normal_logcdf(0, 0, 1), normal_logsf(0, 0, 1), normal_ppf(0.5, 0, 1), normal_logppf(-1, 0, 1))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := normal_pdf(true, 0, 1)\n    b := normal_logpdf([0], 0, 1)\n    c := normal_cdf([[0]], 0, 1)\n    d := normal_logcdf([0], 0, 1)\n    e := normal_logsf(0, 0)\n    f := normal_ppf([0.5], 0, 1)\n    g := normal_logppf([-1], 0, 1)\n    h := normal_logppf(-1, 0)\n    return normal_ppf(0.5, 0)\n",
        );
        for expected in [
            "argument 1 of `normal_pdf` expects number, got `bool`",
            "argument 1 of `normal_logpdf` expects number, got `list`",
            "argument 1 of `normal_cdf` expects number, got `list`",
            "argument 1 of `normal_logcdf` expects number, got `list`",
            "`normal_logsf` expects exactly 3 arguments, got 2",
            "argument 1 of `normal_ppf` expects number, got `list`",
            "argument 1 of `normal_logppf` expects number, got `list`",
            "`normal_logppf` expects exactly 3 arguments, got 2",
            "`normal_ppf` expects exactly 3 arguments, got 2",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_distribution_inference_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (normal_sample(0, 1, 4, 42), normal_fit([-1, 1]), normal_moments(0, 1), normal_log_likelihood([-1, 1], 0, 1), bernoulli_sample(0.25, 4, 42), bernoulli_fit([0, 1]), uniform_sample(-1, 1, 4, 42), uniform_fit([-1, 1]), exponential_sample(2, 4, 42), exponential_fit([0.25, 0.75]), poisson_sample(4, 4, 42), poisson_fit([2, 4, 6]))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := normal_sample(true, 1, 4, 42)\n    b := normal_sample(0, 1, false, 42)\n    c := normal_fit([false])\n    d := bernoulli_fit([false])\n    e := poisson_fit([false])\n    f := exponential_sample(2, 4, [])\n    return uniform_sample(-1, 1, 4)\n",
        );
        for expected in [
            "argument 1 of `normal_sample` expects number, got `bool`",
            "argument 3 of `normal_sample` expects int, got `bool`",
            "argument 1 of `normal_fit` expects iterable[number], got `list`",
            "argument 1 of `bernoulli_fit` expects list[int] | tuple[int], got `list`",
            "argument 1 of `poisson_fit` expects list[int] | tuple[int], got `list`",
            "argument 3 of `exponential_sample` expects int, got `list`",
            "`uniform_sample` expects exactly 4 arguments, got 3",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_statistical_inference_calls_are_checked_from_registry_metadata() {
        assert!(messages(
            "equation good() -> any:\n    return (linear_regression([1, 2, 3], [2, 4, 5]), pearson_test([1, 2, 3], [1, 2, 4]), spearman_test([1, 2, 2], [3, 1, 2]), t_test_1samp([1, 2, 4], 2), t_test_ind([1, 2], [3, 4]), t_test_rel([1, 2], [2, 4]), chi_square_test([10, 20], [15, 15]), anova_oneway([[1, 2], [3, 4]]), mann_whitney_u([1, 2], [3, 4]), ks_normal_test([-1, 0, 1], 0, 1))\n"
        )
        .is_empty());
        let findings = messages(
            "equation bad() -> any:\n    a := linear_regression(true, [1, 2, 3])\n    b := pearson_test([1, 2, 3], false)\n    c := spearman_test([1, false], [1, 2])\n    d := t_test_1samp([1, 2], false)\n    e := t_test_ind(false, [1, 2])\n    f := t_test_rel([1, 2], false)\n    g := chi_square_test(false, [1, 2])\n    h := mann_whitney_u([1, 2], false)\n    i := ks_normal_test([1, 2], false, 1)\n    return linear_regression([1, 2, 3])\n",
        );
        for expected in [
            "argument 1 of `linear_regression` expects iterable[number], got `bool`",
            "argument 2 of `pearson_test` expects iterable[number], got `bool`",
            "argument 1 of `spearman_test` expects iterable[number], got `list`",
            "argument 2 of `t_test_1samp` expects number, got `bool`",
            "argument 1 of `t_test_ind` expects iterable[number], got `bool`",
            "argument 2 of `t_test_rel` expects iterable[number], got `bool`",
            "argument 1 of `chi_square_test` expects iterable[number], got `bool`",
            "argument 2 of `mann_whitney_u` expects iterable[number], got `bool`",
            "argument 2 of `ks_normal_test` expects number, got `bool`",
            "`linear_regression` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    #[test]
    fn equation_bezout_calls_are_checked_from_registry_metadata() {
        assert!(
            messages("equation proof() -> any:\n    return (prove_bezout(-240, 46), verify_bezout(-240, 46, 2, 9, 47))\n").is_empty()
        );
        let findings = messages(
            "equation bad() -> any:\n    a := prove_bezout(true, 46)\n    b := verify_bezout(-240, 46, false, 9, 47)\n    c := verify_bezout(-240, 46, 2)\n    return prove_bezout(240)\n",
        );
        for expected in [
            "argument 1 of `prove_bezout` expects int, got `bool`",
            "argument 3 of `verify_bezout` expects int, got `bool`",
            "`verify_bezout` expects exactly 5 arguments, got 3",
            "`prove_bezout` expects exactly two arguments, got 1",
        ] {
            assert!(
                findings.iter().any(|message| message.contains(expected)),
                "missing {expected:?} in {findings:?}"
            );
        }
    }

    // ------------------------------------------------------------------
    // §3.1 return-type inference (rules in `crate::return_inference`)
    // ------------------------------------------------------------------

    /// Findings per module, so a rule that is deliberately module-local can be
    /// shown to be module-local.
    fn per_module_messages(sources: &[&str]) -> Vec<Vec<String>> {
        let modules: Vec<Module> = sources
            .iter()
            .map(|source| sema_core::parser::parse(source).unwrap())
            .collect();
        let refs: Vec<&Module> = modules.iter().collect();
        check(&refs)
            .into_iter()
            .map(|findings| findings.into_iter().map(|(_, message)| message).collect())
            .collect()
    }

    fn assert_reports(source: &str, expected: &str) {
        let findings = messages(source);
        assert!(
            findings.iter().any(|message| message.contains(expected)),
            "missing {expected:?} in {findings:?}"
        );
    }

    #[test]
    fn private_def_infers_its_return_type_for_callers_in_the_same_module() {
        assert!(messages(
            "def helper(x: int) !{}:\n    return x + 1\n\ndef main() -> None !{}:\n    v: int = helper(1)\n"
        )
        .is_empty());
        assert_reports(
            "def helper(x: int) !{}:\n    return x + 1\n\ndef main() -> None !{}:\n    v: str = helper(1)\n",
            "binding expects `str`, got `int`",
        );
    }

    #[test]
    fn inference_resolves_callees_before_callers_in_either_source_order() {
        for source in [
            "def inner(x: int) !{}:\n    return x + 1\n\ndef outer(x: int) !{}:\n    return inner(x)\n\ndef main() -> None !{}:\n    v: str = outer(1)\n",
            "def outer(x: int) !{}:\n    return inner(x)\n\ndef inner(x: int) !{}:\n    return x + 1\n\ndef main() -> None !{}:\n    v: str = outer(1)\n",
        ] {
            assert_reports(source, "binding expects `str`, got `int`");
        }
    }

    #[test]
    fn exported_def_must_state_its_return_type() {
        assert_reports(
            "pub def exported(x: int) !{}:\n    return x\n",
            "an exported function must state its return type",
        );
        assert!(messages("pub def exported(x: int) -> int !{}:\n    return x\n").is_empty());
    }

    #[test]
    fn incompatible_returns_without_an_annotation_name_both_types() {
        let findings = messages(
            "def mixed(flag: bool) !{}:\n    if flag:\n        return 1\n    return \"two\"\n",
        );
        let message = findings
            .iter()
            .find(|message| message.contains("cannot infer the return type of `mixed`"))
            .unwrap_or_else(|| panic!("no inference conflict in {findings:?}"));
        assert!(
            message.contains("`int`") && message.contains("`str`"),
            "{message}"
        );
    }

    #[test]
    fn a_body_with_no_return_infers_none() {
        assert!(messages(
            "def procedure(x: int) !{}:\n    y = x + 1\n\ndef main() -> None !{}:\n    v: None = procedure(1)\n"
        )
        .is_empty());
        assert_reports(
            "def procedure(x: int) !{}:\n    y = x + 1\n\ndef main() -> None !{}:\n    v: int = procedure(1)\n",
            "binding expects `int`, got `None`",
        );
    }

    #[test]
    fn recursion_without_an_annotation_demands_one_and_an_annotation_breaks_the_cycle() {
        assert_reports(
            "def fact(n: int) !{}:\n    if n < 2:\n        return 1\n    return n * fact(n - 1)\n",
            "`fact` is part of a recursive cycle",
        );
        let mutual = "def even(n: int) !{}:\n    if n == 0:\n        return true\n    return odd(n - 1)\n\ndef odd(n: int) !{}:\n    if n == 0:\n        return false\n    return even(n - 1)\n";
        for name in [
            "`even` is part of a recursive cycle",
            "`odd` is part of a recursive cycle",
        ] {
            assert_reports(mutual, name);
        }
        // One annotation removes `even` from the candidate set, so the cycle
        // has no edge left and `odd` infers normally.
        assert!(messages(
            "def even(n: int) -> bool !{}:\n    if n == 0:\n        return true\n    return odd(n - 1)\n\ndef odd(n: int) !{}:\n    if n == 0:\n        return false\n    return even(n - 1)\n"
        )
        .is_empty());
    }

    #[test]
    fn an_annotation_that_contradicts_the_body_still_errors() {
        assert_reports(
            "def wrong() -> int !{}:\n    return \"text\"\n",
            "returns `str` but the function's return type is `int`",
        );
    }

    #[test]
    fn a_bare_return_beside_a_valued_one_is_an_error_even_when_the_value_is_unknown() {
        assert_reports(
            "def maybe(flag: bool, value) !{}:\n    if flag:\n        return value\n    return\n",
            "bare `return`",
        );
        assert_reports(
            "def maybe(flag: bool) !{}:\n    if flag:\n        return\n    return 1\n",
            "bare `return`",
        );
    }

    #[test]
    fn a_valued_return_in_a_body_that_can_fall_off_its_end_is_an_error() {
        assert_reports(
            "def find(xs: list[int], k: int) !{}:\n    for x in xs:\n        if x == k:\n            return x\n",
            "falls off its end",
        );
        // Every path returns, so there is no implicit exit to disagree with.
        assert!(messages(
            "def pick(flag: bool) !{}:\n    if flag:\n        return 1\n    else:\n        return 2\n\ndef main() -> None !{}:\n    v: int = pick(true)\n"
        )
        .is_empty());
    }

    #[test]
    fn generators_must_state_their_return_type() {
        assert_reports(
            "stream def counter(n: int) !{}:\n    yield n\n",
            "is a generator",
        );
        assert_reports("def counter(n: int) !{}:\n    yield n\n", "is a generator");
    }

    #[test]
    fn a_decorated_def_claims_nothing_about_its_return_type() {
        // The decorator replaces the call's result, so the body's type is not
        // the caller's — the signature stays `any` and nothing is rejected.
        assert!(messages(
            "def memo(fn, args) -> any !{}:\n    return fn\n\n@memo\ndef cached(x: int) !{}:\n    return x\n\ndef main() -> None !{}:\n    v: str = cached(1)\n"
        )
        .is_empty());
    }

    #[test]
    fn an_impl_method_inherits_and_is_checked_against_its_trait_signature() {
        let base = "trait Describe:\n    def describe(self) -> str !{}\n\nstruct Point (Describe):\n    x: int\n\nimpl Describe for Point:\n";
        assert!(messages(&format!(
            "{base}    def describe(self):\n        return \"point\"\n"
        ))
        .is_empty());
        assert_reports(
            &format!("{base}    def describe(self):\n        return 42\n"),
            "returns `int` but the function's return type is `str`",
        );
    }

    #[test]
    fn an_inferred_private_return_does_not_leak_into_a_sibling_module() {
        let findings = per_module_messages(&[
            "def helper(x: int) !{}:\n    return x + 1\n\ndef use_int() -> None !{}:\n    v: str = helper(1)\n",
            "def helper(x: int) !{}:\n    return \"s\"\n\ndef use_str() -> None !{}:\n    v: int = helper(1)\n",
        ]);
        assert!(
            findings[0]
                .iter()
                .any(|message| message.contains("binding expects `str`, got `int`")),
            "{findings:?}"
        );
        assert!(
            findings[1]
                .iter()
                .any(|message| message.contains("binding expects `int`, got `str`")),
            "{findings:?}"
        );
    }

    /// One `probe` whose body applies `operator` to two annotated parameters,
    /// so both operand types are exactly what the row says.
    fn operand_messages(left: &str, operator: &str, right: &str) -> Vec<String> {
        messages(&format!(
            "def probe(a: {left}, b: {right}) -> any !{{}}:\n    return a {operator} b\n"
        ))
    }

    fn operands_rejected(left: &str, operator: &str, right: &str) -> bool {
        operand_messages(left, operator, right)
            .iter()
            .any(|message| message.contains("is not defined for"))
    }

    /// Arithmetic and comparison consult one operand rule, so their verdicts
    /// move together: whatever `a - b` refuses, `a < b` refuses too. The single
    /// deliberate difference is that two strs are orderable without being
    /// subtractable. Before the rule was shared, comparison had no operand
    /// check at all and every cell in the `<` column was "accepted".
    #[test]
    fn arithmetic_and_comparison_agree_on_operand_compatibility() {
        const OPERANDS: &[&str] = &[
            "int",
            "float",
            "rational",
            "str",
            "bool",
            "list[int]",
            "tuple[int, int]",
            "dict[str, int]",
            "set[int]",
            "Tensor",
        ];
        for left in OPERANDS {
            for right in OPERANDS {
                let arithmetic = operands_rejected(left, "-", right);
                let ordering = operands_rejected(left, "<", right);
                // `str > str` is the one pair ordering admits and arithmetic
                // does not; everywhere else the two families must agree.
                let orderable_only = *left == "str" && *right == "str";
                assert_eq!(
                    arithmetic && !orderable_only,
                    ordering,
                    "`{left} - {right}` rejected={arithmetic} but `{left} < {right}` rejected={ordering}"
                );
            }
        }
    }

    /// The boundary itself, pinned against the runtime: `Interp::binary_values`
    /// orders numeric scalars, tensors elementwise, and strs, and answers
    /// `cannot compare <left> and <right>` for everything else.
    #[test]
    fn ordering_operands_follow_the_runtime_comparison_rule() {
        for operator in ["<", "<=", ">", ">="] {
            // The numeric tower is deliberate (§3.1): mixed int/float compares
            // exactly, and a tensor compares elementwise.
            for (left, right) in [
                ("int", "float"),
                ("int", "int"),
                ("float", "rational"),
                ("str", "str"),
                ("Tensor", "Tensor"),
                ("Tensor", "float"),
                ("any", "str"),
            ] {
                assert!(
                    !operands_rejected(left, operator, right),
                    "`{left} {operator} {right}` must stay legal"
                );
            }
            for (left, right) in [
                ("float", "str"),
                ("str", "int"),
                ("bool", "bool"),
                ("bool", "float"),
                ("list[int]", "list[int]"),
                ("tuple[int, int]", "tuple[int, int]"),
                ("dict[str, int]", "dict[str, int]"),
                ("set[int]", "set[int]"),
                ("Tensor", "str"),
            ] {
                assert!(
                    operands_rejected(left, operator, right),
                    "`{left} {operator} {right}` must be refused"
                );
            }
        }
        // The diagnostic names the operator and both operand types, exactly as
        // the arithmetic one does.
        assert!(
            operand_messages("float", ">", "str")
                .iter()
                .any(|message| message == "operator `Gt` is not defined for `float` and `str`"),
            "{:?}",
            operand_messages("float", ">", "str")
        );
        assert!(
            operand_messages("float", "+", "str")
                .iter()
                .any(|message| message == "operator `Add` is not defined for `float` and `str`"),
            "{:?}",
            operand_messages("float", "+", "str")
        );
    }

    /// A nominal type is comparable when the author said so — through an
    /// `Ord` conformance or an `operator` declaration — and not otherwise.
    /// `maximum[T: Ord]` rides on the first of those.
    #[test]
    fn nominal_operands_need_ordering_evidence() {
        const ORDER: &str = concat!(
            "trait Eq:\n",
            "    def eq(self, other: Self) -> bool !{}\n",
            "\n",
            "trait Ord (Eq):\n",
            "    def compare(self, other: Self) -> int !{}\n",
            "    def less(self, other: Self) -> bool !{}:\n",
            "        return self.compare(other) < 0\n",
            "    def eq(self, other: Self) -> bool !{}:\n",
            "        return self.compare(other) == 0\n",
            "    def max2(self, other: Self) -> Self !{}:\n",
            "        return other if self.less(other) else self\n",
            "\n",
            "struct Ver (Ord):\n",
            "    major: int\n",
            "    def compare(self, other: Ver) -> int !{}:\n",
            "        return self.major - other.major\n",
            "\n",
            "struct Plain:\n",
            "    n: int\n",
            "\n",
        );
        let probe = |body: &str| messages(&format!("{ORDER}{body}"));
        assert!(
            probe("def pick(a: Ver, b: Ver) -> bool !{}:\n    return a < b\n").is_empty(),
            "an `Ord` conformer must stay comparable"
        );
        assert!(
            probe(
                "def maximum[T: Ord](xs: list[T]) -> T !{}:\n    mut best = xs[0]\n    for x in xs[1:]:\n        best = best.max2(x)\n    return best\n"
            )
            .is_empty(),
            "a bounded generic must not be judged on its type variable"
        );
        // No conformance, no operator: the runtime answers
        // `cannot compare Plain and Plain`, and so does the checker.
        assert!(
            probe("def pick(a: Plain, b: Plain) -> bool !{}:\n    return a < b\n")
                .iter()
                .any(|message| message == "operator `Lt` is not defined for `Plain` and `Plain`"),
            "{:?}",
            probe("def pick(a: Plain, b: Plain) -> bool !{}:\n    return a < b\n")
        );
        // `Ord` speaks for `compare(self, other: Self)`, so it says nothing
        // about a mixed pair.
        assert!(probe("def pick(a: Ver) -> bool !{}:\n    return a < 2\n")
            .iter()
            .any(|message| message.contains("is not defined for `Ver` and `int`")),);
        // The same rule guards arithmetic, and a declared `operator` settles it.
        assert!(
            probe("def add(a: Plain, b: Plain) -> any !{}:\n    return a + b\n")
                .iter()
                .any(|message| message == "operator `Add` is not defined for `Plain` and `Plain`"),
        );
        assert!(probe(
            "operator +(a: Plain, b: Plain) -> Plain !{}:\n    return a\n\ndef add(a: Plain, b: Plain) -> any !{}:\n    return a + b\n"
        )
        .is_empty());
    }

    /// A list or tuple reduction answers its element, not its container, and
    /// keeps the exactness the runtime keeps. Measured: `min([1, 2, 3])` is
    /// `1`, `sum([1, 2, 3])` is `6`, `sum([1, 2], start=0.5)` is `3.5`,
    /// `mean([1, 3])` is the rational `2/1`, and `mean([1.0, 2.0])` is `1.5`.
    #[test]
    fn sequence_reductions_answer_the_element_the_runtime_returns() {
        for (expression, expected) in [
            ("min([1, 2, 3])", "int"),
            ("max([1, 2, 3])", "int"),
            ("min([1.0, 2.0])", "float"),
            ("min(3, 1)", "int"),
            ("sum([1, 2, 3])", "int"),
            ("sum([1.0, 2.0])", "float"),
            ("sum([1, 2], start=0.5)", "float"),
            ("sum([1, 2], 0.5)", "float"),
            ("mean([1, 3])", "rational"),
            ("mean([1.0, 2.0])", "float"),
            ("all([true, false])", "bool"),
            ("any([true, false])", "bool"),
        ] {
            assert_eq!(inferred_type("0", expression), expected, "{expression}");
        }
        // The container echo is what made `min(xs) < 5` a false positive.
        assert!(
            messages("def probe(xs: list[int]) -> bool !{}:\n    return min(xs) < 5\n").is_empty()
        );
    }

    /// A `shape` argument describes the result, so the rank is its length.
    /// Measured: `ones([2, 3])` is `Tensor[2, 3]` and `zeros([2, 2, 2])` is
    /// `Tensor[2, 2, 2]`, where the old nesting-depth reading said rank 1.
    #[test]
    fn shape_constructors_rank_by_the_shape_length() {
        for (expression, expected) in [
            ("ones([2, 3])", "tensor[float, rank=2]"),
            ("zeros([2, 2, 2])", "tensor[float, rank=3]"),
            ("ones((2, 3))", "tensor[float, rank=2]"),
            ("full([2, 2], 3.0)", "tensor[float, rank=2]"),
            ("reshape(arange(6), [2, 3])", "tensor[float, rank=2]"),
            // Data, not a shape: the nesting depth is the rank.
            ("tensor([[1.0, 2.0], [3.0, 4.0]])", "tensor[float, rank=2]"),
            // `eye`'s dimension is named `n`, not `shape`, and `eye(2)` is 2x2
            // rather than rank 1, so it must keep its unknown rank.
            ("eye(2)", "tensor[float]"),
            ("ones(3)", "tensor[float]"),
        ] {
            assert_eq!(inferred_type("0", expression), expected, "{expression}");
        }
        // The rank feeds the reduction rule: a rank-2 input loses one axis.
        assert_eq!(
            inferred_type("0", "sum(ones([2, 3]), axis=0)"),
            "tensor[float, rank=1]"
        );
    }
}

/// Native completion uses the checker's lexical facts and the same registry.
/// Unknown/dynamic values return no native namespace rather than guessing from
/// a spelling that a parameter or local binding may shadow.
pub struct MemberCompletion {
    pub name: String,
    pub detail: String,
    pub documentation: String,
    pub constant: bool,
}
impl MemberCompletion {
    fn native(row: &crate::native_registry::NativeSignature) -> Self {
        Self {
            name: if row.name == "*" {
                row.example
                    .split('(')
                    .next()
                    .unwrap_or(row.name)
                    .rsplit('.')
                    .next()
                    .unwrap_or(row.name)
                    .to_string()
            } else {
                row.name.to_string()
            },
            detail: row.signature(),
            documentation: row.doc.to_string(),
            constant: row.kind == crate::native_registry::MemberKind::Constant,
        }
    }
}

pub(crate) fn native_completion_members(
    module: &Module,
    imports: &ImportedNames,
    offset: u32,
    name: &str,
) -> Option<Vec<MemberCompletion>> {
    fn parameters(params: &[Param], reg: &Registry, env: &mut TypeEnv) {
        for param in params {
            env.set(
                param.name.clone(),
                param
                    .ty
                    .as_ref()
                    .map(|ty| base_of(ty, &reg.types, &reg.traits))
                    .unwrap_or(Base::Any),
            );
        }
    }
    fn contains(body: &Block, offset: u32) -> bool {
        body.first()
            .zip(body.last())
            .is_some_and(|(first, last)| first.span.start <= offset && offset <= last.span.end)
    }
    fn prefix(body: &Block, offset: u32, reg: &Registry, mut env: TypeEnv) -> TypeEnv {
        for statement in body {
            if statement.span.end <= offset {
                check_stmt(statement, reg, None, &mut env, &mut Vec::new());
                continue;
            }
            if statement.span.start > offset {
                break;
            }
            match &statement.kind {
                StmtKind::Def(def) => {
                    parameters(&def.params, reg, &mut env);
                    return prefix(&def.body, offset, reg, env);
                }
                StmtKind::If { arms, else_ } => {
                    if let Some(body) = arms
                        .iter()
                        .map(|(_, body)| body)
                        .chain(else_.iter())
                        .find(|body| contains(body, offset))
                    {
                        return prefix(body, offset, reg, env);
                    }
                }
                StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
                    return prefix(body, offset, reg, env)
                }
                StmtKind::For { pattern, body, .. } => {
                    bind_pattern(pattern, Base::Any, reg, &mut env);
                    return prefix(body, offset, reg, env);
                }
                StmtKind::Match { arms, .. } => {
                    if let Some(arm) = arms.iter().find(|arm| contains(&arm.body, offset)) {
                        bind_pattern(&arm.pattern, Base::Any, reg, &mut env);
                        return prefix(&arm.body, offset, reg, env);
                    }
                }
                StmtKind::With { head, body } => {
                    match head {
                        WithHead::Bind { name, value } => {
                            let native = capture_native_value(value, &env, reg);
                            let name = name.join(".");
                            env.set(name.clone(), infer_expr(value, reg, &env));
                            if let Some(native) = native {
                                env.native_values.insert(name, native);
                            }
                        }
                        WithHead::Expr {
                            value,
                            as_: Some(name),
                        } => env.set(name.clone(), infer_expr(value, reg, &env)),
                        _ => {}
                    }
                    return prefix(body, offset, reg, env);
                }
                StmtKind::Expect {
                    head,
                    body,
                    excepts,
                } => {
                    if contains(body, offset) {
                        if let ExpectHead::Bind { name, .. } = head {
                            env.set(name.clone(), Base::Any);
                        }
                        return prefix(body, offset, reg, env);
                    }
                    if let Some(arm) = excepts.iter().find(|arm| contains(&arm.body, offset)) {
                        if let Some(name) = &arm.as_ {
                            env.set(name.clone(), Base::Any);
                        }
                        return prefix(&arm.body, offset, reg, env);
                    }
                }
                StmtKind::Directive {
                    body: Some(body), ..
                } => return prefix(body, offset, reg, env),
                _ => {}
            }
            break;
        }
        env
    }
    let mut reg = build_registry(&[module]);
    for origin in imports.values() {
        origin.register_functions(&mut reg);
    }
    activate_module_context(&reg, module);
    let imported = ImportedTypes::resolve_functions(Some(imports), &reg);
    imported.install(&reg);
    let mut env = imported.env();
    for declaration in &module.decls {
        match &declaration.kind {
            DeclKind::Stmt(statement) => {
                check_stmt(statement, &reg, None, &mut env, &mut Vec::new())
            }
            DeclKind::Model { name, .. } => env.set(name.clone(), Base::Named("Model".to_string())),
            _ => {}
        }
    }
    for declaration in &module.decls {
        if declaration.span.start <= offset && offset <= declaration.span.end {
            match &declaration.kind {
                DeclKind::Def(def) | DeclKind::Provide(def, _) => {
                    parameters(&def.params, &reg, &mut env);
                    env = prefix(&def.body, offset, &reg, env);
                }
                DeclKind::Agent(agent) => {
                    parameters(&agent.callable.params, &reg, &mut env);
                    env = prefix(&agent.callable.body, offset, &reg, env);
                }
                DeclKind::Circuit(circuit) => {
                    parameters(&circuit.callable.params, &reg, &mut env);
                    env = prefix(&circuit.callable.body, offset, &reg, env);
                }
                DeclKind::Test { body, .. } => env = prefix(body, offset, &reg, env),
                DeclKind::Suite(suite) => env = prefix(&suite.body, offset, &reg, env),
                DeclKind::Bridge(bridge) => {
                    if !contains(&bridge.items, offset) {
                        return None;
                    }
                    env = prefix(&bridge.items, offset, &reg, env);
                }
                _ => {}
            }
            break;
        }
    }
    let value = Expr {
        span: sema_core::span::Span::dummy(),
        kind: ExprKind::Name(name.to_string()),
    };
    match known_native_value(&value, &env, &reg) {
        Some(NativeValue::Namespace(module)) => return Some(crate::native_registry::members(module).map(MemberCompletion::native).collect()),
        Some(NativeValue::Embedded(members)) => return Some(members.iter().map(|(name, value)| match value {
            Some(NativeValue::Callable(row, _)) => MemberCompletion::native(row),
            Some(NativeValue::Source(source)) if source.signature(&reg).is_some() => {
                let signature = source.signature(&reg).expect("registered source callable");
                MemberCompletion {
                name: name.clone(),
                detail: format!("{}({}) -> {} !{{{}}}", name,
                    signature.params.iter().map(|(name, ty, default, _)| format!("{name}: {}{}", show(ty), if *default { " = …" } else { "" })).collect::<Vec<_>>().join(", "),
                    show(&signature.ret), signature.effects.as_ref().map(|row| row.iter().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_else(|| "?".into())),
                documentation: "Source-defined wrapper; its declared keyword and default-argument rules apply.".into(), constant: false,
                }
            },
            _ => MemberCompletion { name: name.clone(), detail: "module export".into(), documentation: String::new(), constant: false },
        }).collect()),
        _ => {}
    }
    let ty = infer_expr(&value, &reg, &env);
    let receiver = match &ty {
        Base::Str => "str",
        Base::Bytes => "bytes",
        Base::List | Base::ListOf(_) => "list",
        Base::Dict | Base::DictOf(_, _) => "dict",
        Base::Tensor { .. } => "Tensor",
        Base::Quantity(_) => "Quantity",
        Base::Named(name) if name.starts_with("Task[") => "Task",
        Base::Named(name) if !reg.structs.contains_key(name) => name,
        _ => return None,
    };
    crate::native_registry::modules()
        .find(|module| {
            matches!(module,
        crate::native_registry::NativeModule::Receiver(_) if module.label() == receiver)
        })
        .map(|module| {
            crate::native_registry::members(module)
                .map(MemberCompletion::native)
                .collect()
        })
}
