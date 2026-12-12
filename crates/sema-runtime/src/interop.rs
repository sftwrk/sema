//! Real foreign execution for declarative `bridge` blocks (§5.10 / §5.44).
//!
//! Replaces the tier-0 synthesize/kernel fallback for bridge-exposed defs with
//! genuine cross-language calls:
//!
//! - **`python.inline` / `python.isolated`** — run REAL Python through the
//!   persistent [`pybridge`](crate::pybridge) worker (a file `from "…py"` or an
//!   inline `begin python … end python` block).
//! - **`js.component`** — run REAL TypeScript/JavaScript through a persistent
//!   Node worker (Node ≥23 strips TS types natively).
//! - **`c.abi`** — call a REAL C symbol through `libloading`, building the shared
//!   library from the sibling `.c` when needed (see [`cabi`](crate::cabi)).
//!
//! Sema values marshal to JSON at the boundary (structs → objects, enums → their
//! variant name); the foreign return is coerced back to the def's declared type.
//! The caller's `require`/`ensure`/`check` then validate the crossing exactly as
//! before — the boundary is real, and still governed.
//!
//! Failure is explicit (§5.40): an absent or unsupported foreign toolchain is
//! journaled as `bridge.unavailable` and rejected by the fail-closed native
//! dispatcher. Foreign results are never synthesized. A runtime that launches
//! and then fails propagates its original typed error.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use num_traits::ToPrimitive;
use sema_core::ast::{
    AssignTarget, BridgeDecl, Directive, Expr, ExprKind, FnDef, Lit, StmtKind, Type, TypeKind,
    TypeParam,
};
use sema_core::span::Span;

use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{type_last_name, Ctx, Interp};
use crate::value::{TensorData, TensorVal, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LiveBridgeFamily {
    Python,
    JavaScript,
    C,
}

pub(crate) fn live_bridge_family(mode: &str) -> Option<LiveBridgeFamily> {
    match mode {
        "python.inline" | "python.isolated" => Some(LiveBridgeFamily::Python),
        "js.component" => Some(LiveBridgeFamily::JavaScript),
        "c.abi" => Some(LiveBridgeFamily::C),
        _ => None,
    }
}

#[derive(Debug)]
pub(crate) struct BridgeTimeoutDirectiveError {
    pub span: Span,
    pub message: String,
}

const C_ABI_TIMEOUT_UNSUPPORTED: &str =
    "`timeout` is unsupported for `c.abi` bridges because in-process native calls are not interruptible";

fn expression_begins_with(expression: &Expr, word: &str) -> bool {
    match &expression.kind {
        ExprKind::Name(name) => name == word,
        ExprKind::Attr { obj, .. }
        | ExprKind::Index { obj, .. }
        | ExprKind::Slice { obj, .. }
        | ExprKind::SemIndex { obj, .. }
        | ExprKind::Call { func: obj, .. } => expression_begins_with(obj, word),
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => expression_begins_with(expr, word),
        ExprKind::Binary { left, .. }
        | ExprKind::Sim { left, .. }
        | ExprKind::Tap { value: left, .. } => expression_begins_with(left, word),
        ExprKind::Cond { then, .. } => expression_begins_with(then, word),
        ExprKind::Is { value, .. } => expression_begins_with(value, word),
        _ => false,
    }
}

fn assignment_targets(target: &AssignTarget, word: &str) -> bool {
    match target {
        AssignTarget::Name(name) => name == word,
        AssignTarget::Expr(expression) => expression_begins_with(expression, word),
        AssignTarget::Pattern(pattern) => pattern_targets(pattern, word),
    }
}

fn pattern_targets(pattern: &sema_core::ast::Pattern, word: &str) -> bool {
    match &pattern.kind {
        sema_core::ast::PatternKind::Bind(name) => name == word,
        sema_core::ast::PatternKind::Ctor { path, args, fields } => {
            path.iter().any(|name| name == word)
                || args.iter().any(|pattern| pattern_targets(pattern, word))
                || fields
                    .iter()
                    .any(|(name, pattern)| name == word || pattern_targets(pattern, word))
        }
        sema_core::ast::PatternKind::Tuple(items) | sema_core::ast::PatternKind::Or(items) => {
            items.iter().any(|pattern| pattern_targets(pattern, word))
        }
        _ => false,
    }
}

/// Parse the optional bridge request ceiling `timeout <duration>` (§5.10,
/// §5.55) without allowing a malformed directive to collapse to the default.
/// Static checking and runtime lowering both use this function so their
/// accepted syntax and bounds cannot diverge.
pub(crate) fn bridge_request_timeout(
    decl: &BridgeDecl,
) -> Result<Option<Duration>, BridgeTimeoutDirectiveError> {
    let mut directive = None;
    for statement in &decl.items {
        let misuse = |message: &str| BridgeTimeoutDirectiveError {
            span: statement.span,
            message: message.into(),
        };
        match &statement.kind {
            StmtKind::Directive { name, args, .. } if matches!(name, Directive::Custom(word) if word == "timeout_ms") =>
            {
                let fix = match args.first().map(|arg| &arg.kind) {
                    Some(ExprKind::Lit(Lit::Int(ms))) => format!("`timeout {ms}ms`"),
                    Some(ExprKind::Lit(Lit::Str(ms))) => format!("`timeout {ms}ms`"),
                    _ => "`timeout 5s`".into(),
                };
                return Err(misuse(&format!(
                    "`timeout_ms` was renamed: write {fix} (the timeout is a duration literal)"
                )));
            }
            StmtKind::Directive { name, .. } if name == &Directive::Timeout => {
                if directive.is_some() {
                    return Err(misuse("`timeout` may appear at most once in a bridge"));
                }
                directive = Some(statement);
            }
            StmtKind::Expr(expression) if expression_begins_with(expression, "timeout") => {
                return Err(misuse(
                    "`timeout` must use bridge directive syntax (`timeout 5s`) without parentheses or operators",
                ));
            }
            StmtKind::Assign { target, .. } if assignment_targets(target, "timeout") => {
                return Err(misuse(
                    "`timeout` must use bridge directive syntax (`timeout 5s`) and cannot be assigned",
                ));
            }
            StmtKind::Field(field) if field.name == "timeout" => {
                return Err(misuse(
                    "`timeout` must use bridge directive syntax (`timeout 5s`) and cannot be declared as a field",
                ));
            }
            _ => {}
        }
    }

    let Some(statement) = directive else {
        return Ok(None);
    };
    let StmtKind::Directive {
        args, kwargs, body, ..
    } = &statement.kind
    else {
        unreachable!("timeout directive was selected structurally")
    };
    if args.len() != 1 || !kwargs.is_empty() || body.is_some() {
        return Err(BridgeTimeoutDirectiveError {
            span: statement.span,
            message: "`timeout` takes exactly one duration literal (`timeout 5s`) and no keyword arguments or body".into(),
        });
    }
    let timeout = crate::budget::duration_millis(
        &args[0],
        crate::pybridge::process_limits::MAX_WORKER_REQUEST_TIMEOUT,
    )
    .map_err(|message| BridgeTimeoutDirectiveError {
        span: args[0].span,
        message: format!("`timeout` {message}"),
    })?;
    if decl.mode == "c.abi" {
        return Err(BridgeTimeoutDirectiveError {
            span: statement.span,
            message: C_ABI_TIMEOUT_UNSUPPORTED.into(),
        });
    }
    Ok(Some(timeout))
}

impl LiveBridgeFamily {
    pub(crate) fn effect_scope(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::JavaScript => "js",
            Self::C => "c",
        }
    }
}

/// What a bridge-exposed def needs to reach its real foreign implementation.
pub(crate) struct BridgeTarget {
    /// e.g. `python.inline`, `python.isolated`, `js.component`, `c.abi`.
    pub mode: String,
    /// Exact live backend family; unsupported or spoofed modes never dispatch.
    pub family: Option<LiveBridgeFamily>,
    /// Immutable source captured while the module was registered.
    pub source: Option<crate::bridge_source::BridgeSourceSnapshot>,
    /// Exact native compiler admitted before a C source prepare phase.
    pub compiler: Option<crate::cabi::CCompilerIdentity>,
    /// Inline `begin <lang> … end <lang>` source, if present.
    pub inline: Option<(String, String)>,
    /// `link "path" [sha256="…"]` for the C ABI.
    pub link: Option<(String, Option<String>)>,
    /// `symbol "name"` inside the expose def (C ABI).
    pub symbol: Option<String>,
    /// Stable id for module caching (module::bridge).
    pub cache_id: String,
    /// Parsed per-request ceiling. `Err` preserves an invalid directive so
    /// runtime lowering cannot silently substitute the ordinary default.
    pub request_timeout: Result<Option<Duration>, BridgeTimeoutDirectiveError>,
}

impl BridgeTarget {
    pub(crate) fn effect_scope(&self, name: &str) -> Option<String> {
        let family = self.family?.effect_scope();
        Some(format!(
            "{family}:v1:bridge={}:member={}",
            crate::bridge_source::percent_encode_resource(&self.cache_id),
            crate::bridge_source::percent_encode_resource(name)
        ))
    }

    pub(crate) fn approval_resource(&self, name: &str, def: &FnDef) -> Result<String, String> {
        let phase = (self.family == Some(LiveBridgeFamily::C)).then(|| {
            if self
                .source
                .as_ref()
                .is_some_and(|source| source.kind == "c-source")
            {
                "prepare"
            } else {
                "execute"
            }
        });
        self.approval_resource_for_phase(name, def, phase)
    }

    pub(crate) fn requires_c_compiler(&self) -> bool {
        self.family == Some(LiveBridgeFamily::C)
            && self
                .source
                .as_ref()
                .is_some_and(|source| source.kind == "c-source")
    }

    pub(crate) fn c_discovery_resource(&self, name: &str, def: &FnDef) -> Result<String, String> {
        self.approval_resource_for_phase(name, def, Some("discover"))
    }

    pub(crate) fn c_execution_resource(
        &self,
        name: &str,
        def: &FnDef,
        translation_sha256: &str,
        artifact_sha256: &str,
    ) -> Result<String, String> {
        let mut resource = self.approval_resource_for_phase(name, def, Some("execute"))?;
        resource.push_str(&format!(
            ":translation_sha256={translation_sha256}:artifact_sha256={artifact_sha256}"
        ));
        Ok(resource)
    }

    fn approval_resource_for_phase(
        &self,
        name: &str,
        def: &FnDef,
        phase: Option<&str>,
    ) -> Result<String, String> {
        let encode = crate::bridge_source::percent_encode_resource;
        let mut resource = format!(
            "bridge:v1:mode={}:id={}:fn={}",
            encode(&self.mode),
            encode(&self.cache_id),
            encode(name)
        );
        if let Some(source) = &self.source {
            resource.push_str(&format!(
                ":kind={}:path={}:sha256={}",
                source.kind,
                encode(&source.logical_path),
                source.sha256
            ));
        } else if let Some((path, digest)) = &self.link {
            resource.push_str(&format!(
                ":kind=c-prebuilt:path={}:sha256={}",
                encode(path),
                digest.as_deref().unwrap_or("missing")
            ));
        } else {
            resource.push_str(":kind=none");
        }
        if self.family == Some(LiveBridgeFamily::C) {
            let symbol = self.symbol.as_deref().unwrap_or(name);
            crate::cabi::validate_c_symbol(symbol)?;
            resource.push_str(&format!(
                ":symbol={}:abi={}",
                encode(symbol),
                encode(&crate::cabi::c_signature_identity(def)?)
            ));
            if self.requires_c_compiler() && phase != Some("discover") {
                let compiler = self.compiler.as_ref().ok_or_else(|| {
                    "C source bridge requires an approval-bound compiler identity".to_string()
                })?;
                resource.push_str(&format!(
                    ":compiler_path={}:compiler_sha256={}",
                    encode(&compiler.path),
                    compiler.sha256
                ));
                if let (
                    Some(linker_path),
                    Some(linker_sha256),
                    Some(sysroot_path),
                    Some(sysroot_settings_sha256),
                ) = (
                    compiler.linker_path.as_deref(),
                    compiler.linker_sha256.as_deref(),
                    compiler.sysroot_path.as_deref(),
                    compiler.sysroot_settings_sha256.as_deref(),
                ) {
                    resource.push_str(&format!(
                        ":linker_path={}:linker_sha256={linker_sha256}:sysroot_path={}:sysroot_settings_sha256={sysroot_settings_sha256}",
                        encode(linker_path),
                        encode(sysroot_path)
                    ));
                }
                if let Some(manifest_sha256) = compiler.toolchain_manifest_sha256.as_deref() {
                    resource.push_str(&format!(":toolchain_manifest_sha256={manifest_sha256}"));
                }
            }
        }
        if let Some(phase) = phase {
            resource.push_str(&format!(":phase={}", encode(phase)));
        }
        Ok(resource)
    }
}

pub(crate) fn validate_bridge_call(
    target: &BridgeTarget,
    params: &[Value],
    def: &FnDef,
) -> Result<(), String> {
    match target.family {
        Some(LiveBridgeFamily::Python) => marshal_json_args(params, "Python bridge").map(|_| ()),
        Some(LiveBridgeFamily::JavaScript) => {
            marshal_json_args(params, "JavaScript bridge").map(|_| ())
        }
        Some(LiveBridgeFamily::C) => crate::cabi::validate_c_call(def, params),
        None => Ok(()),
    }
}

fn validate_type_argument_arity(
    name: &str,
    parameters: &[TypeParam],
    arguments: &[Type],
) -> Result<(), String> {
    if parameters.is_empty() && !arguments.is_empty() {
        return Err(format!("{name} does not accept type arguments"));
    }
    if !arguments.is_empty() && arguments.len() != parameters.len() {
        return Err(format!(
            "{name} expects exactly {} type argument(s), got {}",
            parameters.len(),
            arguments.len()
        ));
    }
    Ok(())
}

fn substitute_type_parameters(ty: &Type, parameters: &[TypeParam], arguments: &[Type]) -> Type {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            if path.len() == 1 {
                if let Some(index) = parameters
                    .iter()
                    .position(|parameter| parameter.name == path[0])
                {
                    return arguments.get(index).cloned().unwrap_or_else(|| Type {
                        span: ty.span,
                        kind: TypeKind::Named {
                            path: vec!["any".to_string()],
                            args: Vec::new(),
                        },
                    });
                }
            }
            Type {
                span: ty.span,
                kind: TypeKind::Named {
                    path: path.clone(),
                    args: args
                        .iter()
                        .map(|arg| substitute_type_parameters(arg, parameters, arguments))
                        .collect(),
                },
            }
        }
        TypeKind::Tuple(items) => Type {
            span: ty.span,
            kind: TypeKind::Tuple(
                items
                    .iter()
                    .map(|item| substitute_type_parameters(item, parameters, arguments))
                    .collect(),
            ),
        },
        TypeKind::Union(items) => Type {
            span: ty.span,
            kind: TypeKind::Union(
                items
                    .iter()
                    .map(|item| substitute_type_parameters(item, parameters, arguments))
                    .collect(),
            ),
        },
        TypeKind::Fn {
            params,
            ret,
            effects,
        } => Type {
            span: ty.span,
            kind: TypeKind::Fn {
                params: params
                    .iter()
                    .map(|param| substitute_type_parameters(param, parameters, arguments))
                    .collect(),
                ret: Box::new(substitute_type_parameters(ret, parameters, arguments)),
                effects: effects.clone(),
            },
        },
        TypeKind::None => ty.clone(),
    }
}

impl Interp {
    /// Locate the bridge exposing `def` (matched by name *and* span so two
    /// bridges exposing the same fn name never collide). Returns None for a plain
    /// `ported def`; the caller reports that no admitted implementation exists.
    pub(crate) fn bridge_target_for(
        &self,
        module: &str,
        name: &str,
        span: Span,
    ) -> Option<BridgeTarget> {
        for (bridge_key, info) in &self.bridges {
            if info.module != module {
                continue;
            }
            let decl = &info.decl;
            if !bridge_exposes(decl, name, span) {
                continue;
            }
            let inline = decl.items.iter().find_map(|s| match &s.kind {
                StmtKind::Foreign { lang, text } => Some((lang.clone(), text.clone())),
                _ => None,
            });
            let link = directive_str(decl, &Directive::Link)
                .map(|(path, kw)| (path, kw.get("sha256").cloned()));
            let symbol = expose_directive_str(decl, name, &Directive::Symbol).map(|(s, _)| s);
            let request_timeout = bridge_request_timeout(decl);
            return Some(BridgeTarget {
                mode: decl.mode.clone(),
                family: live_bridge_family(&decl.mode),
                source: info.source.clone(),
                compiler: None,
                inline,
                link,
                symbol,
                request_timeout,
                cache_id: bridge_key.clone(),
            });
        }
        None
    }

    /// Consume stored bridge timeout syntax/family errors before argument,
    /// governance, approval, compiler, or foreign-runtime work can mask them.
    pub(crate) fn validate_bridge_timeout(
        &self,
        ctx: &Ctx,
        target: &BridgeTarget,
    ) -> ExecResult<()> {
        match &target.request_timeout {
            Ok(_) => Ok(()),
            Err(error) => self.err_at(ctx, error.span, "BridgeConfigError", &error.message),
        }
    }

    /// Reject C execution modes that must fail before any compiler discovery,
    /// approval preparation, or dynamic loading can occur.
    pub(crate) fn preflight_bridge_call(
        &self,
        ctx: &Ctx,
        target: &BridgeTarget,
        span: Span,
    ) -> ExecResult<()> {
        if target.family != Some(LiveBridgeFamily::C) {
            return Ok(());
        }
        if self.governed() {
            return self.err_at(
                ctx,
                span,
                "GovernanceError",
                "in-process C ABI calls are disabled for governed runs until the native bridge executes in an isolated worker",
            );
        }
        if self.debug_protocol_active() {
            return self.err_at(
                ctx,
                span,
                "DebugUnsupported",
                "in-process C ABI calls are disabled under DAP because native stdout cannot be framed safely",
            );
        }
        let source_kind = target
            .source
            .as_ref()
            .map(|source| source.kind)
            .unwrap_or("missing");
        if let Err(error) = crate::cabi::require_qualified_c_abi_platform(source_kind) {
            return self.err_at(ctx, span, "CAbiPlatformError", &error);
        }
        Ok(())
    }

    /// Try to run a bridge-exposed def against its real foreign implementation.
    /// Returns `None` when `name` is not a bridge export, its mode has no live
    /// backend, or its toolchain is unavailable. The caller converts every such
    /// unresolved declaration into a typed failure.
    pub(crate) fn call_bridge(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        def: &Rc<FnDef>,
    ) -> Option<ExecResult<Value>> {
        let family = target.family?;
        let request_timeout = match &target.request_timeout {
            Ok(Some(timeout)) => *timeout,
            Ok(None) => crate::pybridge::process_limits::DEFAULT_WORKER_LIMITS.timeout,
            Err(error) => {
                return Some(self.err_at(ctx, error.span, "BridgeConfigError", &error.message))
            }
        };
        if let Err(error) = self.preflight_bridge_call(ctx, target, def.span) {
            return Some(Err(error));
        }
        let ret = def.ret.clone();
        let span = def.span;
        let outcome = match family {
            LiveBridgeFamily::Python => {
                self.py_bridge_call(ctx, target, name, params, span, request_timeout)
            }
            LiveBridgeFamily::JavaScript => {
                self.js_bridge_call(ctx, target, name, params, span, request_timeout)
            }
            LiveBridgeFamily::C => self.c_bridge_call(ctx, target, name, params, def, span),
        };
        match outcome {
            BridgeOutcome::Value(v) => match ret.as_ref() {
                Some(ty) => match self.coerce_to_type(v, ty) {
                    Ok(value) => Some(Ok(value)),
                    Err(reason) => Some(self.err_at(
                        ctx,
                        span,
                        "BridgeTypeError",
                        &format!(
                            "bridge {name} returned an invalid {}: {reason}",
                            type_last_name(ty)
                        ),
                    )),
                },
                None => Some(Ok(v)),
            },
            BridgeOutcome::Error(e) => Some(Err(e)),
            // Toolchain unavailable: journal the exact cause. Strict mode emits
            // it here; otherwise the fail-closed dispatcher emits BridgeError.
            BridgeOutcome::Unavailable(why) => {
                self.journal.record(
                    "bridge.unavailable",
                    &[("fn", name.to_string()), ("reason", why.clone())],
                );
                if self.strict {
                    Some(self.err_at(
                        ctx,
                        span,
                        "BridgeError",
                        &format!("bridge {name}: {why} (SEMA_STRICT)"),
                    ))
                } else {
                    None
                }
            }
        }
    }

    /// Coerce a JSON-shaped foreign return into the def's declared Sema type.
    pub(crate) fn coerce_to_type(&self, v: Value, ty: &Type) -> Result<Value, String> {
        let TypeKind::Named { path, args } = &ty.kind else {
            return match &ty.kind {
                TypeKind::Union(types) => {
                    let mut errors = Vec::with_capacity(types.len());
                    for candidate in types {
                        match self.coerce_to_type(v.clone(), candidate) {
                            Ok(value) => return Ok(value),
                            Err(error) => errors.push(error),
                        }
                    }
                    Err(format!(
                        "value did not match any union arm: {}",
                        errors.join("; ")
                    ))
                }
                TypeKind::None if matches!(v, Value::None) => Ok(v),
                TypeKind::None => Err(format!("expected None, got {}", v.type_name())),
                TypeKind::Tuple(types) => self.coerce_external_tuple(v, types),
                TypeKind::Fn { .. } => {
                    Err("foreign JSON cannot represent a Sema function value".to_string())
                }
                TypeKind::Named { .. } => unreachable!(),
            };
        };
        let name = path.last().cloned().unwrap_or_default();
        match name.as_str() {
            "any" | "Any" => Ok(v),
            "None" | "none" if matches!(&v, Value::None) => Ok(v),
            "None" | "none" => Err(format!("expected None, got {}", v.type_name())),
            "int" | "Int" | "ZZ" | "i64" | "i32" | "u64" | "u32" | "i16" | "u16" | "i8" | "u8" => {
                coerce_external_integer(v, &name)
            }
            "f32" | "f64" | "float" => match v {
                Value::Int(value) => Ok(Value::Float(value as f64)),
                Value::BigInt(value) => value
                    .to_f64()
                    .filter(|value| value.is_finite())
                    .map(Value::Float)
                    .ok_or_else(|| "exact int is outside the finite f64 range".to_string()),
                value @ Value::Float(_) => Ok(value),
                other => Err(format!("expected {name}, got {}", other.type_name())),
            },
            "f8" | "f16" | "bf16" => Err(format!(
                "foreign JSON codec does not yet implement explicit {name} rounding"
            )),
            "QQ" | "Rational" | "rational" => crate::calls::coerce_exact_rational(v),
            "complex" | "Complex" => match v {
                Value::Domain(domain) if crate::domains::type_name(&domain) == "complex" => {
                    Ok(Value::Domain(domain))
                }
                other => Err(format!("expected complex, got {}", other.type_name())),
            },
            "interval" | "Interval" => match v {
                Value::Domain(domain) if crate::domains::type_name(&domain) == "interval" => {
                    Ok(Value::Domain(domain))
                }
                other => Err(format!("expected interval, got {}", other.type_name())),
            },
            "quaternion" | "Quaternion" => match v {
                Value::Domain(domain) if crate::domains::type_name(&domain) == "quaternion" => {
                    Ok(Value::Domain(domain))
                }
                other => Err(format!("expected quaternion, got {}", other.type_name())),
            },
            "quantity" | "Quantity" => coerce_quantity(v, args),
            "duration" => coerce_dimension(v, Some(("duration".into(), sema_core::units::TIME))),
            "modint" | "ModInt" => match v {
                Value::Domain(domain) if crate::domains::type_name(&domain) == "modint" => {
                    Ok(Value::Domain(domain))
                }
                other => Err(format!("expected modint, got {}", other.type_name())),
            },
            "decimal" | "Decimal" => match v {
                Value::Domain(domain) if crate::domains::type_name(&domain) == "decimal" => {
                    Ok(Value::Domain(domain))
                }
                other => Err(format!("expected decimal, got {}", other.type_name())),
            },
            "Tensor" | "tensor" => match v {
                value @ Value::Tensor(_) => Ok(value),
                other => crate::tensor::from_value(&other)
                    .map_err(|_| format!("expected Tensor, got {}", other.type_name())),
            },
            "bool" => match v {
                value @ Value::Bool(_) => Ok(value),
                other => Err(format!("expected bool, got {}", other.type_name())),
            },
            "Truth" => match v {
                value @ Value::Truth(_) => Ok(value),
                other => Err(format!("expected Truth, got {}", other.type_name())),
            },
            "str" | "String" => match v {
                value @ Value::Str(_) => Ok(value),
                other => Err(format!("expected {name}, got {}", other.type_name())),
            },
            "bytes" => match v {
                value @ Value::Bytes(_) => Ok(value),
                other => Err(format!("expected bytes, got {}", other.type_name())),
            },
            "Signal" => {
                if args.len() != 1 {
                    return Err("Signal expects exactly one payload type".to_string());
                }
                if !signal_payload_type_supported(&args[0]) {
                    return Err(format!(
                        "Signal payload type `{}` is not durably JSON-representable",
                        args[0].canonical()
                    ));
                }
                let Value::Struct(signal) = v else {
                    return Err("expected Signal value".to_string());
                };
                if signal.ty != "Signal" {
                    return Err(format!("expected Signal, got {}", signal.ty));
                }
                let schema = args[0].canonical();
                let schema_sha256 = crate::observation::sha256_hex(schema.as_bytes());
                let mut fields = signal.fields.borrow_mut();
                if !matches!(fields.get("__signal_id"), Some(Value::Str(_))) {
                    return Err("Signal value has no runtime identity".to_string());
                }
                if let Some(Value::Str(existing)) = fields.get("__signal_schema") {
                    if existing.as_str() != schema {
                        return Err(format!(
                            "Signal schema is already bound to `{existing}`, not `{schema}`"
                        ));
                    }
                }
                fields.insert("__signal_schema".to_string(), Value::str(schema));
                fields.insert(
                    "__signal_schema_sha256".to_string(),
                    Value::str(schema_sha256),
                );
                drop(fields);
                Ok(Value::Struct(signal))
            }
            "list" | "List" => {
                if args.len() > 1 {
                    return Err(format!("{name} expects at most one type argument"));
                }
                let inner = args.first();
                match v {
                    Value::List(items) => {
                        let (coerced, changed) = {
                            let values = items.borrow();
                            self.coerce_sequence_values(&values, inner)?
                        };
                        if changed {
                            Ok(Value::list(coerced))
                        } else {
                            Ok(Value::List(items))
                        }
                    }
                    Value::Tensor(tensor) => {
                        let values = tensor_list_values(&tensor)?;
                        let (coerced, _) = self.coerce_sequence_values(&values, inner)?;
                        Ok(Value::list(coerced))
                    }
                    other => return Err(format!("expected {name}, got {}", other.type_name())),
                }
            }
            "set" | "Set" | "FiniteSet" => {
                if args.len() > 1 {
                    return Err(format!("{name} expects at most one type argument"));
                }
                let Value::FiniteSet(original) = v else {
                    return Err(format!("expected {name}, got {}", v.type_name()));
                };
                let (coerced, changed) = self.coerce_sequence_values(
                    &original.values().cloned().collect::<Vec<_>>(),
                    args.first(),
                )?;
                if changed {
                    Value::finite_set(coerced).map_err(|error| error.message)
                } else {
                    Ok(Value::FiniteSet(original))
                }
            }
            "dict" | "Dict" | "Map" => {
                if !matches!(args.len(), 0 | 2) {
                    return Err(format!("{name} expects zero or two type arguments"));
                }
                let Value::Dict(original) = v else {
                    return Err(format!("expected {name}, got {}", v.type_name()));
                };
                let (coerced, changed) = {
                    let values = original.borrow();
                    let mut coerced = DictVal::new();
                    let mut changed = false;
                    for (key, value) in values.entries() {
                        let coerced_key = match args.first() {
                            Some(key_type) => self.coerce_to_type(key.clone(), key_type)?,
                            None => key.clone(),
                        };
                        let coerced_value = match args.get(1) {
                            Some(value_type) => self.coerce_to_type(value.clone(), value_type)?,
                            None => value.clone(),
                        };
                        changed |= !same_runtime_representation(key, &coerced_key)
                            || !same_runtime_representation(value, &coerced_value);
                        if coerced
                            .try_insert(coerced_key, coerced_value)
                            .map_err(|error| format!("invalid coerced dictionary key: {error}"))?
                            .is_some()
                        {
                            return Err("dictionary key collision after type coercion".to_string());
                        }
                    }
                    (coerced, changed)
                };
                if changed {
                    Ok(Value::Dict(Rc::new(std::cell::RefCell::new(coerced))))
                } else {
                    Ok(Value::Dict(original))
                }
            }
            "tuple" | "Tuple" => self.coerce_external_tuple(v, args),
            "Result" if args.len() != 2 => {
                Err("Result expects exactly two type arguments".to_string())
            }
            "Result" => {
                let Value::Enum(result) = v else {
                    return Err("expected native Result.Ok or Result.Err".to_string());
                };
                if result.enum_name != "Result" || result.payload.len() != 1 {
                    return Err(
                        "expected native Result.Ok or Result.Err with exactly one payload"
                            .to_string(),
                    );
                }
                let payload_type = match result.variant.as_str() {
                    "Ok" => &args[0],
                    "Err" => &args[1],
                    _ => return Err("expected native Result.Ok or Result.Err".to_string()),
                };
                let original = &result.payload[0];
                let coerced = self.coerce_to_type(original.clone(), payload_type)?;
                if same_runtime_representation(original, &coerced) {
                    Ok(Value::Enum(result))
                } else {
                    Ok(Value::enum_val("Result", &result.variant, vec![coerced]))
                }
            }
            "Option" if args.len() != 1 => {
                Err("Option expects exactly one type argument".to_string())
            }
            "Option" => match v {
                Value::None => Ok(Value::None),
                Value::Enum(option) if option.enum_name == "Option" => {
                    if option.variant != "Some" || option.payload.len() != 1 {
                        return Err(format!(
                            "expected Option.Some with exactly one payload or None, got {}",
                            Value::Enum(option).display()
                        ));
                    }
                    let original = option.payload[0].clone();
                    let coerced = self.coerce_to_type(original.clone(), &args[0])?;
                    if same_runtime_representation(&original, &coerced) {
                        Ok(Value::Enum(option))
                    } else {
                        Ok(Value::some(coerced))
                    }
                }
                inner => self.coerce_to_type(inner, &args[0]).map(Value::some),
            },
            _ => {
                // Enum from its variant name (e.g. TS returns "low" -> RiskLevel.low).
                if let Some(info) = self.enums.get(&name) {
                    validate_type_argument_arity(&name, &info.decl.type_params, args)?;
                    if let Value::Enum(value) = &v {
                        let variant = info
                            .decl
                            .variants
                            .iter()
                            .find(|variant| variant.name == value.variant);
                        let Some(variant) = variant else {
                            return Err(format!(
                                "expected a valid {name} variant, got {}",
                                v.display()
                            ));
                        };
                        if value.enum_name != name || variant.params.len() != value.payload.len() {
                            return Err(format!(
                                "expected a valid {name} variant, got {}",
                                v.display()
                            ));
                        }
                        let mut payload = Vec::with_capacity(value.payload.len());
                        let mut changed = false;
                        for (item, parameter) in value.payload.iter().zip(&variant.params) {
                            let coerced = match &parameter.ty {
                                Some(ty) => {
                                    let ty = substitute_type_parameters(
                                        ty,
                                        &info.decl.type_params,
                                        args,
                                    );
                                    self.coerce_to_type(item.clone(), &ty)?
                                }
                                None => item.clone(),
                            };
                            changed |= !same_runtime_representation(item, &coerced);
                            payload.push(coerced);
                        }
                        if changed {
                            return Ok(Value::enum_val(&name, &value.variant, payload));
                        }
                        return Ok(v);
                    }
                    if let Value::Str(text) = &v {
                        if let Some(variant) = info.decl.variants.iter().find(|variant| {
                            variant.name == text.as_str() && variant.params.is_empty()
                        }) {
                            return Ok(Value::enum_val(&name, &variant.name, Vec::new()));
                        }
                    }
                    return Err(format!(
                        "expected a valid {name} variant, got {}",
                        v.display()
                    ));
                }
                // Struct from a JSON object: coerce each declared field.
                if let Some(sinfo) = self.structs.get(&name) {
                    validate_type_argument_arity(&name, &sinfo.decl.type_params, args)?;
                    let original = match &v {
                        Value::Struct(value) if value.ty == name => Some(value.clone()),
                        _ => None,
                    };
                    let source = match &v {
                        Value::Dict(values) => values
                            .borrow()
                            .string_entries()
                            .map_err(|_| format!("{name} object requires string field keys"))?
                            .into_iter()
                            .map(|(key, value)| (key.to_string(), value.clone()))
                            .collect(),
                        Value::Struct(value) if value.ty == name => value.fields.borrow().clone(),
                        _ => return Err(format!("expected {name} object, got {}", v.type_name())),
                    };
                    if let Some(extra) = source.keys().find(|key| {
                        !sinfo
                            .decl
                            .fields
                            .iter()
                            .any(|field| field.name == key.as_str())
                    }) {
                        return Err(format!("unknown field `{extra}` for {name}"));
                    }
                    let mut fields = BTreeMap::new();
                    let mut changed = false;
                    for field in &sinfo.decl.fields {
                        let value = source.get(&field.name).ok_or_else(|| {
                            format!("missing required field `{}` for {name}", field.name)
                        })?;
                        let field_type =
                            substitute_type_parameters(&field.ty, &sinfo.decl.type_params, args);
                        let coerced = self.coerce_to_type(value.clone(), &field_type)?;
                        changed |= !same_runtime_representation(value, &coerced);
                        fields.insert(field.name.clone(), coerced);
                    }
                    if !changed {
                        if let Some(original) = original {
                            return Ok(Value::Struct(original));
                        }
                    }
                    return Ok(Value::Struct(Rc::new(crate::value::StructVal {
                        ty: name.clone(),
                        fields: std::cell::RefCell::new(fields),
                    })));
                }
                Err(format!(
                    "unsupported foreign return type `{name}`; use an explicit supported codec"
                ))
            }
        }
    }

    fn coerce_sequence_values(
        &self,
        values: &[Value],
        inner: Option<&Type>,
    ) -> Result<(Vec<Value>, bool), String> {
        let mut coerced = Vec::with_capacity(values.len());
        let mut changed = false;
        for value in values {
            let next = match inner {
                Some(element_type) => self.coerce_to_type(value.clone(), element_type)?,
                None => value.clone(),
            };
            changed |= !same_runtime_representation(value, &next);
            coerced.push(next);
        }
        Ok((coerced, changed))
    }

    fn coerce_external_tuple(&self, value: Value, types: &[Type]) -> Result<Value, String> {
        match value {
            Value::Tuple(values) => match self.coerce_tuple_values(&values, types)? {
                Some(converted) => Ok(Value::tuple(converted)),
                None => Ok(Value::Tuple(values)),
            },
            Value::List(values) => {
                let values = values.borrow();
                let converted = self
                    .coerce_tuple_values(&values, types)?
                    .unwrap_or_else(|| values.clone());
                Ok(Value::tuple(converted))
            }
            other => Err(format!("expected tuple, got {}", other.type_name())),
        }
    }

    /// Preserve the tuple's identity when annotations only validate it. Otherwise
    /// a tuple nested in a mutable list/struct falsely marks its owner changed and
    /// silently detaches later mutations. Allocate only after a real conversion.
    fn coerce_tuple_values(
        &self,
        values: &[Value],
        types: &[Type],
    ) -> Result<Option<Vec<Value>>, String> {
        if !types.is_empty() && values.len() != types.len() {
            return Err(format!(
                "expected tuple of length {}, got {}",
                types.len(),
                values.len()
            ));
        }
        let mut converted = None::<Vec<Value>>;
        for (index, (value, ty)) in values.iter().zip(types).enumerate() {
            let next = self.coerce_to_type(value.clone(), ty)?;
            if let Some(items) = &mut converted {
                items.push(next);
            } else if !same_runtime_representation(value, &next) {
                let mut items = Vec::with_capacity(values.len());
                items.extend_from_slice(&values[..index]);
                items.push(next);
                converted = Some(items);
            }
        }
        Ok(converted)
    }
}

pub(crate) fn signal_payload_type_supported(ty: &Type) -> bool {
    match &ty.kind {
        TypeKind::Fn { .. } => false,
        TypeKind::Tuple(items) | TypeKind::Union(items) => {
            !items.is_empty() && items.iter().all(signal_payload_type_supported)
        }
        TypeKind::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or_default();
            match name {
                "None" | "none" | "bool" | "int" | "Int" | "ZZ" | "i64" | "i32" | "u64" | "u32"
                | "i16" | "u16" | "i8" | "u8" | "float" | "f64" | "f32" | "str" | "String" => {
                    args.is_empty()
                }
                "list" | "List" | "Option" => {
                    args.len() == 1 && signal_payload_type_supported(&args[0])
                }
                "tuple" | "Tuple" => {
                    !args.is_empty() && args.iter().all(signal_payload_type_supported)
                }
                "dict" | "Dict" | "Map" => {
                    args.len() == 2
                        && signal_payload_type_supported(&args[0])
                        && signal_payload_type_supported(&args[1])
                }
                _ => false,
            }
        }
        TypeKind::None => true,
    }
}

fn tensor_list_values(tensor: &TensorVal) -> Result<Vec<Value>, String> {
    if tensor.shape.is_empty() {
        return Err("expected list, got Tensor scalar".to_string());
    }
    Ok(match &tensor.data {
        TensorData::F64(data) => tensor_axis_values_f64(&tensor.shape, data),
        TensorData::Bool(data) => tensor_axis_values_bool(&tensor.shape, data),
        TensorData::Complex(data) => tensor_axis_values_complex(&tensor.shape, data),
    })
}

fn tensor_axis_values_f64(shape: &[usize], data: &[f64]) -> Vec<Value> {
    if shape.len() == 1 {
        return data.iter().copied().map(Value::Float).collect();
    }
    let stride = shape[1..].iter().product::<usize>();
    (0..shape[0])
        .map(|index| {
            let start = index * stride;
            let end = start + stride;
            Value::list(tensor_axis_values_f64(&shape[1..], &data[start..end]))
        })
        .collect()
}

fn tensor_axis_values_bool(shape: &[usize], data: &[u8]) -> Vec<Value> {
    if shape.len() == 1 {
        return data.iter().map(|value| Value::Bool(*value != 0)).collect();
    }
    let stride = shape[1..].iter().product::<usize>();
    (0..shape[0])
        .map(|index| {
            let start = index * stride;
            let end = start + stride;
            Value::list(tensor_axis_values_bool(&shape[1..], &data[start..end]))
        })
        .collect()
}

fn tensor_axis_values_complex(shape: &[usize], data: &[sema_math::Complex64]) -> Vec<Value> {
    if shape.len() == 1 {
        return data
            .iter()
            .map(|value| Value::Domain(Rc::new(crate::domains::DomainVal::Complex(*value))))
            .collect();
    }
    let stride = shape[1..].iter().product::<usize>();
    (0..shape[0])
        .map(|index| {
            let start = index * stride;
            let end = start + stride;
            Value::list(tensor_axis_values_complex(&shape[1..], &data[start..end]))
        })
        .collect()
}

fn same_runtime_representation(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::None, Value::None) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::Int(left), Value::Int(right)) => left == right,
        (Value::BigInt(left), Value::BigInt(right)) => left == right,
        (Value::Rational(left), Value::Rational(right)) => left == right,
        (Value::Domain(left), Value::Domain(right)) => Rc::ptr_eq(left, right),
        (Value::Float(left), Value::Float(right)) => left.to_bits() == right.to_bits(),
        (Value::Str(left), Value::Str(right)) => left == right,
        (Value::List(left), Value::List(right)) => Rc::ptr_eq(left, right),
        (Value::Dict(left), Value::Dict(right)) => Rc::ptr_eq(left, right),
        (Value::Tuple(left), Value::Tuple(right)) => Rc::ptr_eq(left, right),
        (Value::Struct(left), Value::Struct(right)) => Rc::ptr_eq(left, right),
        (Value::Enum(left), Value::Enum(right)) => Rc::ptr_eq(left, right),
        (Value::Tensor(left), Value::Tensor(right)) => Rc::ptr_eq(left, right),
        (Value::Bytes(left), Value::Bytes(right)) => Rc::ptr_eq(left, right),
        (Value::FiniteSet(left), Value::FiniteSet(right)) => Rc::ptr_eq(left, right),
        (Value::Truth(left), Value::Truth(right)) => left == right,
        (Value::Fn(left), Value::Fn(right)) => Rc::ptr_eq(left, right),
        (Value::Lambda(left), Value::Lambda(right)) => Rc::ptr_eq(left, right),
        (Value::Builtin(left), Value::Builtin(right)) => Rc::ptr_eq(left, right),
        (Value::Bound(left), Value::Bound(right)) => Rc::ptr_eq(left, right),
        (Value::Model(left), Value::Model(right)) => Rc::ptr_eq(left, right),
        (Value::Policy(left), Value::Policy(right)) => Rc::ptr_eq(left, right),
        (Value::Sim(left), Value::Sim(right)) => left.to_bits() == right.to_bits(),
        (Value::Embedding(left), Value::Embedding(right)) => Rc::ptr_eq(left, right),
        (Value::SparseMatrix(left), Value::SparseMatrix(right)) => Rc::ptr_eq(left, right),
        (Value::Task(left), Value::Task(right)) => Rc::ptr_eq(left, right),
        (Value::Agent(left), Value::Agent(right)) => Rc::ptr_eq(left, right),
        (Value::Circuit(left), Value::Circuit(right)) => Rc::ptr_eq(left, right),
        (Value::Code(left), Value::Code(right)) => Rc::ptr_eq(left, right),
        (Value::Prompt(left), Value::Prompt(right)) => Rc::ptr_eq(left, right),
        (Value::Type(left), Value::Type(right)) => Rc::ptr_eq(left, right),
        (Value::Module(left), Value::Module(right)) => Rc::ptr_eq(left, right),
        (Value::Suite(left), Value::Suite(right)) => Rc::ptr_eq(left, right),
        (Value::Bridge(left), Value::Bridge(right)) => Rc::ptr_eq(left, right),
        (Value::Error(left), Value::Error(right)) => Rc::ptr_eq(left, right),
        (Value::Equation(left), Value::Equation(right)) => Rc::ptr_eq(left, right),
        (Value::Decorated(left), Value::Decorated(right)) => Rc::ptr_eq(left, right),
        (Value::Proceed(left), Value::Proceed(right)) => Rc::ptr_eq(left, right),
        (Value::Physics(left), Value::Physics(right)) => Rc::ptr_eq(left, right),
        _ => false,
    }
}

fn coerce_external_integer(value: Value, ty: &str) -> Result<Value, String> {
    let value = match value {
        value @ (Value::Int(_) | Value::BigInt(_)) => value,
        Value::Float(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value >= i64::MIN as f64
                && value < 9_223_372_036_854_775_808.0 =>
        {
            Value::Int(value as i64)
        }
        other => {
            return Err(format!(
                "expected exact integral {ty}, got {}",
                other.display()
            ))
        }
    };
    let valid = match ty {
        "int" | "Int" | "ZZ" => true,
        "i8" => value
            .as_i64_exact()
            .is_some_and(|value| i8::try_from(value).is_ok()),
        "u8" => value
            .as_u64_exact()
            .is_some_and(|value| u8::try_from(value).is_ok()),
        "i16" => value
            .as_i64_exact()
            .is_some_and(|value| i16::try_from(value).is_ok()),
        "u16" => value
            .as_u64_exact()
            .is_some_and(|value| u16::try_from(value).is_ok()),
        "i32" => value
            .as_i64_exact()
            .is_some_and(|value| i32::try_from(value).is_ok()),
        "u32" => value
            .as_u64_exact()
            .is_some_and(|value| u32::try_from(value).is_ok()),
        "u64" => value.as_u64_exact().is_some(),
        _ => value.as_i64_exact().is_some(),
    };
    valid
        .then_some(value.clone())
        .ok_or_else(|| format!("{} is outside the {ty} range", value.display()))
}

/// The result of attempting a real foreign crossing.
pub(crate) enum BridgeOutcome {
    Value(Value),
    Error(crate::errors::Flow),
    /// The foreign toolchain (interpreter / node / compiler) is not installed.
    Unavailable(String),
}

impl Interp {
    /// Run a `python.inline` / `python.isolated` bridge export against the real
    /// persistent Python worker.
    pub(crate) fn py_bridge_call(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        span: Span,
        request_timeout: Duration,
    ) -> BridgeOutcome {
        let Some(source) = &target.source else {
            return BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "BridgeSourceError",
                &format!("python bridge {name}: no immutable source snapshot"),
            ));
        };
        let text = match source.text() {
            Ok(text) => text,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeSourceError", &error))
            }
        };
        let code = if target.inline.is_some() {
            // Inline blocks keep their in-Sema indentation; dedent for `exec`.
            dedent(text)
        } else {
            text.to_string()
        };

        // Toolchain check first. Ungoverned development may degrade explicitly;
        // governed execution treats any confinement/toolchain failure as fatal.
        if let Err(e) = self.ensure_py() {
            if self.governed() {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "GovernanceError", &e));
            }
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record(
            "bridge.call",
            &[
                ("lang", "python".into()),
                ("fn", name.to_string()),
                ("timeout_ms", request_timeout.as_millis().to_string()),
            ],
        );

        // Load the module once (worker also guards duplicate exec).
        if self.bridge_loaded.insert(target.cache_id.clone()) {
            let req = format!(
                "{{\"op\":\"defmodule\",\"id\":\"{}\",\"filename\":\"{}\",\"code\":\"{}\"}}",
                crate::json::escape(&target.cache_id),
                crate::json::escape(&source.logical_path),
                crate::json::escape(&code)
            );
            if let Err(f) = self.py_request_with_timeout(ctx, &req, span, request_timeout) {
                self.bridge_loaded.remove(&target.cache_id);
                return BridgeOutcome::Error(f);
            }
        }
        let encoded_args = match marshal_json_args(params, "Python bridge") {
            Ok(encoded) => encoded,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "JsonError", &error))
            }
        };
        let req = format!(
            "{{\"op\":\"modcall\",\"id\":\"{}\",\"name\":\"{}\",\"args\":{}}}",
            crate::json::escape(&target.cache_id),
            crate::json::escape(name),
            encoded_args
        );
        match self.py_request_with_timeout(ctx, &req, span, request_timeout) {
            Ok(value) => {
                let scope = crate::pybridge::python_bridge_scope(&target.cache_id, name);
                BridgeOutcome::Value(self.attach_pyobj_scope(value, &scope))
            }
            Err(f) => BridgeOutcome::Error(f),
        }
    }

    /// Build a `Flow` error value (helper: `err_at` returns `Err`, unwrap it).
    pub(crate) fn flow_err(
        &mut self,
        ctx: &Ctx,
        span: Span,
        kind: &str,
        msg: &str,
    ) -> crate::errors::Flow {
        match self.err_at::<Value>(ctx, span, kind, msg) {
            Err(f) => f,
            Ok(_) => unreachable!("err_at always returns Err"),
        }
    }
}

// -- AST helpers -------------------------------------------------------------

fn bridge_exposes(decl: &BridgeDecl, name: &str, span: Span) -> bool {
    for stmt in &decl.items {
        match &stmt.kind {
            StmtKind::Def(d) if d.name == name && d.span == span => return true,
            StmtKind::Directive {
                name: dn,
                body: Some(body),
                ..
            } if dn == &Directive::Expose => {
                for inner in body {
                    if let StmtKind::Def(d) = &inner.kind {
                        if d.name == name && d.span == span {
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// A top-level directive `kw "path" [k="v"]` in the bridge body -> (first string
/// arg, kwargs-as-strings).
fn directive_str(decl: &BridgeDecl, kw: &Directive) -> Option<(String, BTreeMap<String, String>)> {
    for stmt in &decl.items {
        if let StmtKind::Directive {
            name, args, kwargs, ..
        } = &stmt.kind
        {
            if name == kw {
                let path = args.first().and_then(expr_string)?;
                let kvs = kwargs
                    .iter()
                    .filter_map(|(k, e)| expr_string(e).map(|v| (k.clone(), v)))
                    .collect();
                return Some((path, kvs));
            }
        }
    }
    None
}

/// A directive `kw "arg"` inside a specific expose def's body (e.g. `symbol`).
fn expose_directive_str(decl: &BridgeDecl, fn_name: &str, kw: &Directive) -> Option<(String, ())> {
    fn scan(body: &[sema_core::ast::Stmt], fn_name: &str, kw: &Directive) -> Option<String> {
        for s in body {
            if let StmtKind::Def(d) = &s.kind {
                if d.name == fn_name {
                    for inner in &d.body {
                        if let StmtKind::Directive { name, args, .. } = &inner.kind {
                            if name == kw {
                                return args.first().and_then(expr_string);
                            }
                        }
                    }
                }
            }
        }
        None
    }
    for stmt in &decl.items {
        match &stmt.kind {
            StmtKind::Def(_) => {
                if let Some(s) = scan(std::slice::from_ref(stmt), fn_name, kw) {
                    return Some((s, ()));
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == &Directive::Expose => {
                if let Some(s) = scan(body, fn_name, kw) {
                    return Some((s, ()));
                }
            }
            _ => {}
        }
    }
    None
}

fn expr_string(e: &sema_core::ast::Expr) -> Option<String> {
    use sema_core::ast::{ExprKind, FStringPart, Lit};
    match &e.kind {
        ExprKind::Lit(Lit::Str(s)) => Some(s.clone()),
        ExprKind::FString(parts) if parts.len() == 1 => match &parts[0] {
            FStringPart::Lit(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Strip the common leading whitespace from every line (like Python's
/// `textwrap.dedent`), so an indented inline `begin <lang> … end` block execs.
fn dedent(src: &str) -> String {
    let min = src
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    src.lines()
        .map(|l| if l.len() >= min { &l[min..] } else { l })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn type_arg(ty: &Type, i: usize) -> Option<Type> {
    match &ty.kind {
        sema_core::ast::TypeKind::Named { args, .. } => args.get(i).cloned(),
        _ => None,
    }
}

/// Canonical JSON mapping shared by ordinary serialization and every worker.
pub(crate) fn value_to_json(value: &Value) -> Result<String, String> {
    crate::json::try_to_json(value).map_err(|error| error.to_string())
}

pub(crate) fn marshal_json_args(args: &[Value], boundary: &str) -> Result<String, String> {
    let values = Value::list(args.to_vec());
    crate::value::reject_domain_boundary(&values, boundary)?;
    value_to_json(&values)
}

#[cfg(test)]
mod approval_resource_tests {
    use super::*;
    use sema_core::ast::DeclKind;

    fn function(source: &str) -> FnDef {
        let module = sema_core::parser::parse(source).unwrap();
        let DeclKind::Def(definition) = &module.decls[0].kind else {
            panic!("expected function")
        };
        (**definition).clone()
    }

    fn c_target(symbol: &str) -> BridgeTarget {
        BridgeTarget {
            mode: "c.abi".into(),
            family: Some(LiveBridgeFamily::C),
            source: None,
            compiler: None,
            inline: None,
            link: Some(("foreign/lib.dylib".into(), Some("0".repeat(64)))),
            symbol: Some(symbol.into()),
            request_timeout: Ok(None),
            cache_id: "main::native".into(),
        }
    }

    fn c_source_target() -> BridgeTarget {
        BridgeTarget {
            mode: "c.abi".into(),
            family: Some(LiveBridgeFamily::C),
            source: Some(crate::bridge_source::BridgeSourceSnapshot {
                logical_path: "foreign/kernel.c".into(),
                kind: "c-source",
                sha256: "1".repeat(64),
                bytes: Rc::from(&b"double run(double value) { return value; }"[..]),
            }),
            compiler: Some(crate::cabi::CCompilerIdentity {
                path: "/toolchain/cc".into(),
                sha256: "2".repeat(64),
                linker_path: Some("/toolchain/ld".into()),
                linker_sha256: Some("3".repeat(64)),
                sysroot_path: Some("/toolchain/sdk".into()),
                sysroot_settings_sha256: Some("4".repeat(64)),
                toolchain_manifest_sha256: Some("5".repeat(64)),
                #[cfg(target_os = "linux")]
                gcc: None,
            }),
            inline: None,
            link: None,
            symbol: Some("run".into()),
            request_timeout: Ok(None),
            cache_id: "main::native".into(),
        }
    }

    #[test]
    fn c_approval_identity_binds_symbol_and_abi() {
        let unary = function("def run(value: f64) -> f64:\n    pass\n");
        let binary = function("def run(left: f64, right: f64) -> f64:\n    pass\n");
        let safe = c_target("safe").approval_resource("run", &unary).unwrap();
        let danger = c_target("danger").approval_resource("run", &unary).unwrap();
        let changed_abi = c_target("safe").approval_resource("run", &binary).unwrap();
        assert_ne!(safe, danger);
        assert_ne!(safe, changed_abi);
        assert!(safe.contains(":symbol=safe:abi=F64Scalars%281%29:phase=execute"));
    }

    #[test]
    fn c_prepare_approval_binds_compiler_linker_and_sdk_identities() {
        let unary = function("def run(value: f64) -> f64:\n    pass\n");
        let resource = c_source_target().approval_resource("run", &unary).unwrap();
        assert!(resource.contains(":compiler_path=%2Ftoolchain%2Fcc"));
        assert!(resource.contains(&format!(":compiler_sha256={}", "2".repeat(64))));
        assert!(resource.contains(":linker_path=%2Ftoolchain%2Fld"));
        assert!(resource.contains(&format!(":linker_sha256={}", "3".repeat(64))));
        assert!(resource.contains(":sysroot_path=%2Ftoolchain%2Fsdk"));
        assert!(resource.contains(&format!(":sysroot_settings_sha256={}", "4".repeat(64))));
        assert!(resource.contains(&format!(":toolchain_manifest_sha256={}", "5".repeat(64))));
        assert!(resource.ends_with(":phase=prepare"));
    }

    #[test]
    fn c_discovery_approval_precedes_toolchain_identity_reads() {
        let unary = function("def run(value: f64) -> f64:\n    pass\n");
        let mut target = c_source_target();
        target.compiler = None;
        let resource = target.c_discovery_resource("run", &unary).unwrap();
        assert!(resource.contains(":sha256="));
        assert!(resource.contains(":symbol=run:abi=F64Scalars%281%29"));
        assert!(!resource.contains(":compiler_"));
        assert!(resource.ends_with(":phase=discover"));
    }
}

/// Marks an annotation failure caused by a dimension mismatch, so call
/// boundaries raise `DimensionError` (not `TypeError`) with the blame.
pub(crate) const DIMENSION_REASON: &str = "dimension mismatch: ";

/// The error kind an annotation-coercion failure raises.
pub(crate) fn annotation_error_kind(reason: &str) -> &'static str {
    if reason.contains(DIMENSION_REASON) {
        "DimensionError"
    } else {
        "TypeError"
    }
}

/// `Quantity` accepts any quantity; `Quantity[<unit expr>]` (§5.55) only one
/// of that dimension. `Quantity[1]` is dimensionless, i.e. a plain number.
fn coerce_quantity(value: Value, args: &[Type]) -> Result<Value, String> {
    let expected = match args.first().map(|arg| &arg.kind) {
        None => None,
        Some(TypeKind::Named { path, .. }) if path.len() == 1 => Some((
            format!("Quantity[{}]", path[0]),
            sema_core::units::dims_of(&path[0]).map_err(|error| error.to_string())?,
        )),
        Some(_) => return Err("Quantity takes one unit expression, e.g. Quantity[m/s]".into()),
    };
    coerce_dimension(value, expected)
}

/// The one quantity boundary check behind `Quantity`, `Quantity[u]`, and
/// `duration` (≡ `Quantity[s]`): `expected` is the annotation as written plus
/// its dimensions, or `None` for any quantity.
fn coerce_dimension(
    value: Value,
    expected: Option<(String, sema_core::units::Dims)>,
) -> Result<Value, String> {
    let actual = crate::domains::as_quantity_val(&value).map(|quantity| quantity.dimensions());
    match (expected, actual) {
        (None, Some(_)) => Ok(value),
        (Some((_, dims)), Some(actual)) if dims == actual => Ok(value),
        (Some((_, dims)), None)
            if dims == sema_core::units::DIMENSIONLESS
                && matches!(value, Value::Int(_) | Value::Float(_)) =>
        {
            Ok(Value::Float(value.as_f64().unwrap_or_default()))
        }
        (Some((spelling, dims)), actual) => Err(format!(
            "{DIMENSION_REASON}expected {spelling} — {}, got {}",
            sema_core::units::describe_dims(dims),
            match (actual, &value) {
                (Some(actual), _) => format!(
                    "{} ({})",
                    sema_core::units::describe_dims(actual),
                    value.display()
                ),
                (None, Value::Str(text)) => format!(
                    "str \"{text}\"; quantities are literals: write `{text}` without quotes"
                ),
                (None, _) => format!(
                    "{} ({}), which has no dimension",
                    value.type_name(),
                    value.display()
                ),
            }
        )),
        (None, None) => Err(format!("expected Quantity, got {}", value.type_name())),
    }
}
