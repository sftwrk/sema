//! The one place that answers "what effects does this call require?" (§3.6).
//!
//! Before this module the demand of a call was assembled independently at eight
//! sites — five in [`crate::typecheck`], two in [`crate::calls`], one in
//! [`crate::prelude`] — each with its own notion of what an *absent* row means.
//! The effect-inference pass has to derive a function's row from exactly the
//! demand the checker enforces, so every one of those sites now funnels through
//! [`required_effects`].
//!
//! # `Unknown` is not `None`
//!
//! [`EffectDemand::None`] means the callee *provably requires nothing*.
//! [`EffectDemand::Unknown`] means the demand *could not be determined* — an
//! omitted row (§3.6 says the row is inferred, so the demand is whatever the
//! body turns out to need), a call through a function-typed value carrying no
//! row, a foreign boundary, or no static callee at all.
//!
//! Collapsing `Unknown` into `None` is **unsound**: inference would conclude
//! that a function calling an unanalysable callee is pure, and the checker would
//! then admit that function into a caller whose row grants nothing. Every
//! consumer must decide deliberately what to do with `Unknown`; the static
//! checker enforces nothing for it (it cannot name a missing effect it cannot
//! see), which is exactly why inference must never read that silence as purity.
//!
//! [`EffectDemand::enforceable`] is the deliberate "what do I police right now"
//! accessor and yields nothing for `Unknown`; match on the variant when the
//! distinction matters.
//!
//! The call's *argument expressions* are not an input: no site derives demand
//! from them. Endpoint scopes (`fs.read("assets/**")`) come from the declared
//! row, and the concrete resource a call actually touches is policed separately
//! and later by the resource gates in [`crate::native_ops`] and friends.

use std::collections::BTreeSet;

use sema_core::ast::{Effect, EffectRow, Expr, ExprKind, FnDef, Lit};

/// One required effect: the canonical path plus any endpoint scopes the row
/// pins it to.
///
/// `canonical` is the authoritative spelling — the exact text diagnostics print
/// and row containment compares (`fs.read`, `fs.read("assets/**")`, `*`).
/// `scopes` is the runtime's view of the same arguments, already unquoted;
/// it is empty for an unscoped effect and for argument forms the runtime cannot
/// resolve to a resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EffectInstance {
    canonical: String,
    scopes: Vec<String>,
}

impl EffectInstance {
    /// The `!{*}` row reduced to one instance. `EffectRow::Wildcard` names no
    /// entries, so the demand it implies has to be materialized here.
    pub(crate) fn wildcard() -> Self {
        Self {
            canonical: "*".into(),
            scopes: Vec::new(),
        }
    }

    /// Build from an AST row entry (`!{fs.read("assets/**")}`).
    pub(crate) fn from_ast(effect: &Effect) -> Self {
        let path = crate::governor::canonical_effect(&effect.path.join("."));
        if effect.args.is_empty() {
            return Self {
                canonical: path,
                scopes: Vec::new(),
            };
        }
        let rendered = effect
            .args
            .iter()
            .map(|argument| match &argument.kind {
                ExprKind::Lit(Lit::Str(value)) => format!("{value:?}"),
                ExprKind::Name(value) => value.clone(),
                ExprKind::Lit(Lit::Int(value)) => value.to_string(),
                _ => "<dynamic>".into(),
            })
            .collect::<Vec<_>>()
            .join(",");
        // Only string literals and bare names name a resource the runtime can
        // match; other argument forms stay in the rendered spelling but carry
        // no scope, so scoped authority never widens on an unresolvable arg.
        let scopes = effect
            .args
            .iter()
            .filter_map(|argument| match &argument.kind {
                ExprKind::Lit(Lit::Str(value)) | ExprKind::Name(value) => Some(value.clone()),
                _ => None,
            })
            .collect();
        Self {
            canonical: format!("{path}({rendered})"),
            scopes,
        }
    }

    /// Build from a row entry already reduced to text — a `NativeSignature`
    /// table row, or a checker registry row canonicalized at build time.
    /// Alias paths are canonicalized here (idempotent for canonical input).
    pub(crate) fn from_row_entry(entry: &str) -> Self {
        let canonical = match entry.split_once('(') {
            Some((path, arguments)) => {
                format!("{}({arguments}", crate::governor::canonical_effect(path))
            }
            None => crate::governor::canonical_effect(entry),
        };
        let scopes = single_effect_scope(&canonical)
            .map(|(_, scope)| vec![scope.to_string()])
            .unwrap_or_default();
        Self { canonical, scopes }
    }

    /// The canonical spelling, arguments included.
    pub(crate) fn canonical(&self) -> &str {
        &self.canonical
    }

    /// The canonical effect path with any arguments stripped (`fs.read`).
    pub(crate) fn path(&self) -> &str {
        self.canonical
            .split_once('(')
            .map_or(self.canonical.as_str(), |(path, _)| path)
    }

    /// Resource scopes this instance is pinned to; empty means unscoped.
    pub(crate) fn scopes(&self) -> &[String] {
        &self.scopes
    }
}

/// The demand of a directive's inline row (`handle event !{fs.write("out/**")}:`),
/// which the parser carries whole as the `!` kwarg — a list of `path` /
/// `path(args)` items, `[*]` for the wildcard. `None` when no row is written;
/// `Some(vec![])` is `!{}`, a positive claim of purity.
pub(crate) fn directive_row(kwargs: &[(String, Expr)]) -> Option<Vec<EffectInstance>> {
    let (_, row) = kwargs.iter().find(|(key, _)| key == "!")?;
    let ExprKind::List(items) = &row.kind else {
        return Some(Vec::new());
    };
    let entry = |path: &str, args: Vec<Expr>, item: &Expr| {
        if path == "*" {
            return EffectInstance::wildcard();
        }
        EffectInstance::from_ast(&Effect {
            span: item.span,
            path: path.split('.').map(str::to_string).collect(),
            args,
        })
    };
    Some(
        items
            .iter()
            .filter_map(|item| match &item.kind {
                ExprKind::Name(path) => Some(entry(path, Vec::new(), item)),
                ExprKind::Call { func, args } => match &func.kind {
                    ExprKind::Name(path) => Some(entry(path, args.args.clone(), item)),
                    _ => None,
                },
                _ => None,
            })
            .collect(),
    )
}

/// Why a call's effect demand could not be determined. Never treat any of these
/// as purity — see the module documentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnknownReason {
    /// No `!{...}` row was authored: §3.6 says the row is inferred, so the
    /// demand is whatever the body turns out to need.
    InferredRow,
    /// A call through a function-*typed* value whose type carries no row.
    /// `StaticType::Function` cannot record "no row was written", so an empty
    /// row on a function value is indistinguishable from a pure one.
    HigherOrderValue,
    /// A `ported def` or bridge-exposed function with no declared row: the body
    /// is foreign, so no amount of Sema-side inference can recover the demand.
    ForeignBoundary,
    /// No static callee: a dynamic receiver, or a name the checker could not
    /// resolve to any signature.
    DynamicDispatch,
    /// A builtin namespace that gates its own concrete resource further
    /// downstream, after validating and binding it (`lean`, `smt`, `cas`,
    /// `skills`, `python`). The verb alone does not name the demand.
    DeferredResourceGate,
}

/// What a call expression demands of the enclosing function's effect row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EffectDemand {
    /// The callee provably requires nothing.
    None,
    /// The callee requires exactly these effects.
    Requires(Vec<EffectInstance>),
    /// The demand could not be determined. **Not** purity.
    Unknown(UnknownReason),
}

impl EffectDemand {
    /// Effects to police at this call site. `Unknown` yields nothing to police,
    /// because there is no effect to name — callers that need to tell that
    /// apart from proven purity must match on the variant instead.
    pub(crate) fn enforceable(&self) -> &[EffectInstance] {
        match self {
            Self::Requires(effects) => effects,
            Self::None | Self::Unknown(_) => &[],
        }
    }
}

/// The kind of callee behind an already-canonicalized row. It exists to fix
/// what an *absent* row means, which differs per kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CalleeKind {
    /// A user `def` / `agent` / `circuit`.
    UserFn,
    /// A `ported def ... from "..."`.
    Ported,
    /// A `service` interface method backed by a local implementation.
    ServiceImpl,
    /// A user `operator` overload.
    Operator,
    /// A value of function type (parameter, local, struct field).
    FunctionValue,
}

impl CalleeKind {
    fn absent_row(self) -> UnknownReason {
        match self {
            Self::UserFn | Self::ServiceImpl | Self::Operator => UnknownReason::InferredRow,
            Self::Ported => UnknownReason::ForeignBoundary,
            Self::FunctionValue => UnknownReason::HigherOrderValue,
        }
    }
}

/// The callee a call expression resolved to.
pub(crate) enum Callee<'a> {
    /// A callee whose row the static checker already reduced to canonical
    /// strings. `row: None` means no row was authored.
    Canonical {
        kind: CalleeKind,
        row: Option<&'a BTreeSet<String>>,
    },
    /// A native-registry member. Its `&'static` table row is closed and total,
    /// so an empty slice is real purity.
    Native(&'a [&'static str]),
    /// A definition resolved at runtime, read straight from the AST. `foreign`
    /// marks a `ported def` or bridge-exposed function.
    Definition { def: &'a FnDef, foreign: bool },
    /// A builtin namespaced call, `ns.op`.
    Namespaced { ns: &'a str, op: &'a str },
    /// A bare builtin call with no namespace (`embed(...)`, `generate(...)`).
    Builtin { name: &'a str },
    /// No static callee at all.
    Dynamic,
}

impl<'a> Callee<'a> {
    /// A user `def` resolved by name; `foreign` marks a `ported def`.
    pub(crate) fn user_fn(row: Option<&'a BTreeSet<String>>, foreign: bool) -> Self {
        let kind = if foreign {
            CalleeKind::Ported
        } else {
            CalleeKind::UserFn
        };
        Self::Canonical { kind, row }
    }

    /// A `service` method selected from a container-local implementation.
    pub(crate) fn service_impl(row: Option<&'a BTreeSet<String>>) -> Self {
        Self::Canonical {
            kind: CalleeKind::ServiceImpl,
            row,
        }
    }

    /// A user `operator` overload chosen by operand types.
    pub(crate) fn operator(row: Option<&'a BTreeSet<String>>) -> Self {
        Self::Canonical {
            kind: CalleeKind::Operator,
            row,
        }
    }

    /// A call through a value of function type.
    pub(crate) fn function_value(row: &'a BTreeSet<String>) -> Self {
        Self::Canonical {
            kind: CalleeKind::FunctionValue,
            row: Some(row),
        }
    }

    /// A definition the runtime is about to enter. Foreignness is taken from
    /// `ported def ... from "..."`; a bridge-exposed definition carries no such
    /// marker (the `from` sits on the enclosing `bridge`), so a caller that has
    /// already resolved a bridge target must build [`Callee::Definition`]
    /// directly with `foreign: true`.
    pub(crate) fn definition(def: &'a FnDef) -> Self {
        Self::Definition {
            def,
            foreign: def.from.is_some(),
        }
    }
}

/// The effect demand of a call to `callee` — the single authority for that
/// question across the checker, the runtime gate, and effect inference.
///
/// Returning [`EffectDemand::Unknown`] rather than [`EffectDemand::None`] for
/// anything undetermined is the load-bearing property of this API; see the
/// module documentation.
pub(crate) fn required_effects(callee: &Callee<'_>) -> EffectDemand {
    match callee {
        Callee::Dynamic => EffectDemand::Unknown(UnknownReason::DynamicDispatch),
        Callee::Native(effects) => {
            demand(effects.iter().copied().map(EffectInstance::from_row_entry))
        }
        Callee::Definition { def, foreign } => match &def.effects {
            // `!{*}` names no entries, so materialize the one it implies.
            EffectRow::Wildcard(_) => EffectDemand::Requires(vec![EffectInstance::wildcard()]),
            // `Declared(vec![])` is `!{}` — a positive claim of purity.
            EffectRow::Declared(effects) => demand(effects.iter().map(EffectInstance::from_ast)),
            EffectRow::Inferred if *foreign => {
                EffectDemand::Unknown(UnknownReason::ForeignBoundary)
            }
            EffectRow::Inferred => EffectDemand::Unknown(UnknownReason::InferredRow),
        },
        Callee::Canonical { kind, row } => match row {
            // An empty row on a function *value* is an unwritten row, not `!{}`.
            Some(row) if row.is_empty() && *kind == CalleeKind::FunctionValue => {
                EffectDemand::Unknown(UnknownReason::HigherOrderValue)
            }
            Some(row) => demand(
                row.iter()
                    .map(|entry| EffectInstance::from_row_entry(entry)),
            ),
            None => EffectDemand::Unknown(kind.absent_row()),
        },
        Callee::Namespaced { ns, op } => match namespaced_effect(ns, op) {
            Some(effect) => EffectDemand::Requires(vec![EffectInstance::from_row_entry(effect)]),
            None if defers_resource_gate(ns) => {
                EffectDemand::Unknown(UnknownReason::DeferredResourceGate)
            }
            None => EffectDemand::None,
        },
        Callee::Builtin { name } => match builtin_effect(name) {
            Some(effect) => EffectDemand::Requires(vec![EffectInstance::from_row_entry(effect)]),
            None => EffectDemand::None,
        },
    }
}

fn demand(effects: impl Iterator<Item = EffectInstance>) -> EffectDemand {
    let effects = effects.collect::<Vec<_>>();
    if effects.is_empty() {
        return EffectDemand::None;
    }
    EffectDemand::Requires(effects)
}

/// Split a single-argument effect instance into `(path, unquoted scope)`.
/// Multi-argument and escape-bearing forms have no single resource scope and
/// yield `None`, so scoped authority is never widened by a spelling nobody can
/// compare.
pub(crate) fn single_effect_scope(effect: &str) -> Option<(&str, &str)> {
    let (path, argument) = effect.strip_suffix(')')?.split_once('(')?;
    if argument.contains(',') {
        return None;
    }
    let scope = match argument
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    {
        Some(value) if !value.contains('\\') => value,
        Some(_) => return None,
        None => argument,
    };
    Some((path, scope))
}

/// The bare-builtin (namespace-free) effect table. The model-invoking builtins
/// demand their model effect, and `print` — a console-routed log record
/// (§5.27) — demands `observe.record`, exactly like `log.*`, so a `!{}` body
/// cannot print. Everything else the prelude exposes at top level is pure
/// value work.
fn builtin_effect(name: &str) -> Option<&'static str> {
    match name {
        "embed" => Some("model.embed"),
        "generate" | "generate_batch" | "generate_stream" | "caption" | "ocr" | "vqa"
        | "transcribe" | "transcribe_stream" => Some("model.invoke"),
        "print" => Some("observe.record"),
        _ => None,
    }
}

/// Namespaces whose operations bind a concrete resource themselves, after
/// validating it, and run their own scoped gate there. The API verb alone is
/// not the demand, so gating on it here would police the wrong thing.
fn defers_resource_gate(ns: &str) -> bool {
    matches!(ns, "lean" | "smt" | "cas" | "skills" | "python")
}

/// The `(namespace, op)` -> required effect table for builtin namespaced calls.
/// Module-private on purpose: [`required_effects`] is the only way to ask this
/// question, so `None` here can stay deliberately ambiguous between "pure" and
/// "gated downstream" while the public answer distinguishes them.
fn namespaced_effect(ns: &str, op: &str) -> Option<&'static str> {
    match ns {
        "log" => Some("observe.record"),
        "path" => match op {
            "exists" => Some("fs.read"),
            _ => None,
        },
        "fs" => match op {
            "read" | "read_text" | "read_bytes" | "read_json" | "read_csv" | "list" | "exists"
            | "is_dir" | "is_file" => Some("fs.read"),
            "write" | "write_text" | "write_bytes" | "append" | "remove" | "delete" | "mkdir"
            | "touch" | "copy" | "move" | "rename" => Some("fs.write"),
            _ => None,
        },
        "env" => match op {
            "var" | "get" | "read" | "has" | "all" => Some("env.read"),
            "set" | "unset" => Some("env.write"),
            _ => None,
        },
        "memory" => match op {
            "get" | "recall" | "query" | "has" | "keys" | "list" | "search" => Some("memory.read"),
            "set" | "put" | "store" | "retain" | "delete" | "remove" | "forget" | "clear" => {
                Some("memory.write")
            }
            _ => None,
        },
        "proc" => match op {
            "run" | "spawn" | "exec" | "shell" => Some("proc.run"),
            _ => None,
        },
        // `lean.check` owns a two-phase source/pin-bound resource gate after
        // pure arity/type/size/fragment validation and before toolchain I/O.
        "lean" => None,
        // `smt.solve`/`smt.check` validate and parse first, then bind the
        // configured executable spelling into their `proc.run` resource gate.
        "smt" => None,
        // `cas.*` validates and encodes first, then binds the configured Python
        // spelling into its own `proc.run` resource gate before worker startup.
        "cas" => None,
        "net" => match op {
            "connect" | "get" | "delete" | "head" | "post" | "put" | "patch" | "request"
            | "fetch" => Some("net.connect"),
            _ => None,
        },
        "http" => match op {
            "serve" => Some("net.listen"),
            _ => None,
        },
        "code" => match op {
            "exec" => Some("code.exec"),
            "patch" | "hotpatch" | "reload" | "revert" => Some("code.patch"),
            "gen" => Some("model.invoke"),
            _ => None,
        },
        "db" => match op {
            "query" | "read" | "select" | "count" => Some("db.read"),
            "exec" | "write" | "run" | "clear" | "drop" | "insert" => Some("db.write"),
            _ => None,
        },
        "ui" => match op {
            "render" | "show" | "print" | "display" | "update" => Some("ui.render"),
            "notify" | "alert" => Some("ui.notify"),
            "prompt" | "input" => Some("human.approve"),
            _ => None,
        },
        "io" => match op {
            "read_file" | "read" | "lines" | "exists" => Some("fs.read"),
            "write_file" | "write" => Some("fs.write"),
            "print" | "println" | "print_line" => Some("ui.render"),
            "eprint" | "error" => Some("ui.notify"),
            _ => None,
        },
        "csv" => match op {
            "read_rows" => Some("fs.read"),
            _ => None,
        },
        "json" => match op {
            "parse" | "read" | "items" => Some("fs.read"),
            _ => None,
        },
        "yaml" => match op {
            "parse" | "read" => Some("fs.read"),
            _ => None,
        },
        "math" if op == "kernel_batch_f32" => Some("clock.read"),
        "clock" => match op {
            "wall_s" | "wall_now" | "wall_ms" | "mono_ms" => Some("clock.read"),
            "sleep" => Some("clock.sleep"),
            _ => None,
        },
        "semantic" => match op {
            "similar" | "cluster" | "dedup" => Some("model.embed"),
            _ => Some("model.invoke"),
        },
        "observe" => Some("observe.record"),
        "simulation" => Some("observe.record"),
        "event" => Some("event.emit"),
        "config" => Some("config.read"),
        "package" => Some("package.install"),
        // skills.load/dir perform their resource-aware fs.read check after
        // validating and canonicalizing the project-relative path. Context and
        // registration are pure in-memory operations.
        "skills" => None,
        "tools" | "mcp" => Some("ffi.call"),
        // Python operations own a resource-aware gate after their module,
        // callable, or object identity has been validated.
        "python" => None,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sema_core::ast::{CallArgs, Expr};
    use sema_core::span::Span;

    const NO_SPAN: Span = Span { start: 0, end: 0 };

    fn row(entries: &[&str]) -> BTreeSet<String> {
        entries.iter().map(|entry| (*entry).to_string()).collect()
    }

    fn str_expr(value: &str) -> Expr {
        Expr {
            span: NO_SPAN,
            kind: ExprKind::Lit(Lit::Str(value.to_string())),
        }
    }

    fn effect(path: &[&str], args: Vec<Expr>) -> Effect {
        Effect {
            span: NO_SPAN,
            path: path.iter().map(|part| (*part).to_string()).collect(),
            args,
        }
    }

    fn def(name: &str, effects: EffectRow, from: Option<&str>) -> FnDef {
        FnDef {
            span: NO_SPAN,
            decorators: Vec::new(),
            pub_: false,
            simulate: false,
            stream: false,
            mut_: false,
            name: name.to_string(),
            type_params: Vec::new(),
            params: Vec::new(),
            ret: None,
            effects,
            by: None,
            from: from.map(str::to_string),
            body: Vec::new(),
            sig_only: false,
        }
    }

    fn paths(demand: &EffectDemand) -> Vec<&str> {
        demand
            .enforceable()
            .iter()
            .map(EffectInstance::path)
            .collect()
    }

    fn unknown(demand: &EffectDemand) -> Option<UnknownReason> {
        match demand {
            EffectDemand::Unknown(reason) => Some(*reason),
            EffectDemand::None | EffectDemand::Requires(_) => None,
        }
    }

    #[test]
    fn native_table_row_is_authoritative_in_both_directions() {
        let declared = required_effects(&Callee::Native(&["fs.read", "model.invoke"]));
        assert_eq!(paths(&declared), ["fs.read", "model.invoke"]);
        // An empty native row is proven purity, never Unknown: the table is total.
        let pure = required_effects(&Callee::Native(&[]));
        assert_eq!(pure, EffectDemand::None);
        assert_eq!(unknown(&pure), None);
    }

    #[test]
    fn bare_builtin_calls_demand_only_what_the_model_family_needs() {
        assert_eq!(
            paths(&required_effects(&Callee::Builtin { name: "generate" })),
            ["model.invoke"]
        );
        assert_eq!(
            paths(&required_effects(&Callee::Builtin { name: "embed" })),
            ["model.embed"]
        );
        // Value-only builtins are proven pure, not undetermined.
        let pure = required_effects(&Callee::Builtin { name: "len" });
        assert_eq!(pure, EffectDemand::None);
        assert_eq!(unknown(&pure), None);
    }

    #[test]
    fn user_call_row_is_canonicalized_and_an_omitted_row_is_unknown() {
        // `proc.spawn` is an alias spelling; the demand names the canonical op.
        let declared = required_effects(&Callee::user_fn(Some(&row(&["proc.spawn"])), false));
        assert_eq!(paths(&declared), ["proc.run"]);
        // A declared empty row `!{}` is proven purity.
        assert_eq!(
            required_effects(&Callee::user_fn(Some(&row(&[])), false)),
            EffectDemand::None
        );
        assert_eq!(
            unknown(&required_effects(&Callee::user_fn(None, false))),
            Some(UnknownReason::InferredRow)
        );
    }

    #[test]
    fn operator_service_and_namespaced_member_demands() {
        let operator = required_effects(&Callee::operator(Some(&row(&["observe.record"]))));
        assert_eq!(paths(&operator), ["observe.record"]);
        assert_eq!(
            unknown(&required_effects(&Callee::operator(None))),
            Some(UnknownReason::InferredRow)
        );

        let service = required_effects(&Callee::service_impl(Some(&row(&[
            "net.connect(\"https://svc\")",
        ]))));
        assert_eq!(paths(&service), ["net.connect"]);
        assert_eq!(service.enforceable()[0].scopes(), ["https://svc"]);
        assert_eq!(
            unknown(&required_effects(&Callee::service_impl(None))),
            Some(UnknownReason::InferredRow)
        );

        let member = required_effects(&Callee::Namespaced {
            ns: "fs",
            op: "write",
        });
        assert_eq!(paths(&member), ["fs.write"]);
        // A namespace that binds its own resource downstream is not pure here.
        assert_eq!(
            unknown(&required_effects(&Callee::Namespaced {
                ns: "python",
                op: "call"
            })),
            Some(UnknownReason::DeferredResourceGate)
        );
    }

    #[test]
    fn method_call_on_a_definition_keeps_endpoint_scopes() {
        let method = def(
            "fetch",
            EffectRow::Declared(vec![effect(&["fs", "read"], vec![str_expr("assets/**")])]),
            None,
        );
        let demand = required_effects(&Callee::definition(&method));
        assert_eq!(paths(&demand), ["fs.read"]);
        assert_eq!(
            demand.enforceable()[0].canonical(),
            "fs.read(\"assets/**\")"
        );
        assert_eq!(demand.enforceable()[0].scopes(), ["assets/**"]);
    }

    #[test]
    fn a_declared_row_distinguishes_empty_from_wildcard_from_omitted() {
        // `!{}` is a positive claim of purity, `!{*}` demands everything, and a
        // missing row is neither.
        assert_eq!(
            required_effects(&Callee::definition(&def(
                "pure",
                EffectRow::Declared(Vec::new()),
                None
            ))),
            EffectDemand::None
        );
        let wild = def("anything", EffectRow::Wildcard(NO_SPAN), None);
        assert_eq!(paths(&required_effects(&Callee::definition(&wild))), ["*"]);
        assert_eq!(
            unknown(&required_effects(&Callee::definition(&def(
                "todo",
                EffectRow::Inferred,
                None
            )))),
            Some(UnknownReason::InferredRow)
        );
    }

    #[test]
    fn a_dynamic_argument_renders_but_never_grants_a_scope() {
        let dynamic = Expr {
            span: NO_SPAN,
            kind: ExprKind::Call {
                func: Box::new(str_expr("x")),
                args: CallArgs {
                    args: Vec::new(),
                    kwargs: Vec::new(),
                },
            },
        };
        let call = def(
            "sink",
            EffectRow::Declared(vec![effect(&["fs", "write"], vec![dynamic])]),
            None,
        );
        let demand = required_effects(&Callee::definition(&call));
        assert_eq!(
            demand.enforceable()[0].canonical(),
            "fs.write(<dynamic>)",
            "an unresolvable argument stays visible in the spelling"
        );
        assert!(
            demand.enforceable()[0].scopes().is_empty(),
            "but it must never widen scoped authority"
        );
    }

    // The two cases the effect-inference pass must never read as purity.

    #[test]
    fn call_through_a_function_typed_parameter_is_unknown() {
        // A function type carries no "was a row written?" bit, so an empty row
        // on a function *value* cannot be proven pure.
        assert_eq!(
            unknown(&required_effects(&Callee::function_value(&row(&[])))),
            Some(UnknownReason::HigherOrderValue)
        );
        // An unresolved callee is likewise undetermined, for a different reason.
        assert_eq!(
            unknown(&required_effects(&Callee::Dynamic)),
            Some(UnknownReason::DynamicDispatch)
        );
        // A function type that *does* carry a row is determined.
        assert_eq!(
            paths(&required_effects(&Callee::function_value(&row(&[
                "model.invoke"
            ])))),
            ["model.invoke"]
        );
    }

    #[test]
    fn foreign_and_bridge_calls_without_a_row_are_unknown() {
        // `ported def haversine(...) from "vendor/haversine.py"`: no Sema body
        // exists to infer a row from.
        let ported = def(
            "haversine",
            EffectRow::Inferred,
            Some("vendor/haversine.py"),
        );
        assert_eq!(
            unknown(&required_effects(&Callee::definition(&ported))),
            Some(UnknownReason::ForeignBoundary)
        );
        // A bridge-exposed function reaches the runtime as an ordinary FnDef;
        // its foreignness comes from the enclosing bridge declaration.
        let exposed = def("classify", EffectRow::Inferred, None);
        assert_eq!(
            unknown(&required_effects(&Callee::Definition {
                def: &exposed,
                foreign: true
            })),
            Some(UnknownReason::ForeignBoundary)
        );
        // Declaring the row makes the same foreign call determined — a foreign
        // boundary must not silently drop an authored `!{ffi.call}`.
        let declared = def(
            "classify",
            EffectRow::Declared(vec![effect(&["ffi", "call"], Vec::new())]),
            None,
        );
        let demand = required_effects(&Callee::Definition {
            def: &declared,
            foreign: true,
        });
        assert_eq!(paths(&demand), ["ffi.call"]);
        assert_eq!(unknown(&demand), None);
    }
}
