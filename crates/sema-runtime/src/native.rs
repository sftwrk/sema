//! Fail-closed extern dispatch for `ported def` and bridge-exposed functions.
//!
//! A declarative `bridge` (§5.10) runs its real foreign implementation via
//! [`crate::interop`] and re-validates the result at the caller's boundary.
//! Plain ports without an admitted translation, unsupported bridge modes, and
//! unavailable bridge adapters fail with typed errors. Foreign results are
//! never guessed from a function name or synthesized from its contracts.

use std::rc::Rc;

use sema_core::ast::FnDef;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::Value;

pub fn call_native(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    params: &[Value],
    def: &Rc<FnDef>,
) -> ExecResult<Value> {
    let mut bridge_target = interp.bridge_target_for(&ctx.module, name, def.span);
    if let Some(target) = bridge_target.as_mut() {
        interp.validate_bridge_timeout(ctx, target)?;
        if let Err(error) = crate::interop::validate_bridge_call(target, params, def) {
            return interp.err_at(ctx, def.span, "BridgeArgumentError", &error);
        }
        interp.preflight_bridge_call(ctx, target, def.span)?;
        if target.requires_c_compiler() {
            let discovery_resource = match target.c_discovery_resource(name, def) {
                Ok(resource) => resource,
                Err(error) => {
                    return interp.err_at(ctx, def.span, "BridgeDefinitionError", &error);
                }
            };
            let discovery_scope = target
                .effect_scope(name)
                .expect("C source bridge has a live effect scope");
            interp.journal.record(
                "bridge.c.discover",
                &[("resource", discovery_resource.clone())],
            );
            interp.check_effect_op_scoped_resource(
                ctx,
                def.span,
                "ffi.call",
                &discovery_scope,
                &discovery_resource,
            )?;
            target.compiler = if let Some(compiler) = interp.c_compilers.get(&target.cache_id) {
                Some(compiler.clone())
            } else {
                match crate::cabi::resolve_c_compiler() {
                    Ok(compiler) => {
                        interp
                            .c_compilers
                            .insert(target.cache_id.clone(), compiler.clone());
                        Some(compiler)
                    }
                    Err(error) => {
                        return interp.err_at(ctx, def.span, "BridgeCompilerError", &error);
                    }
                }
            };
        }
    }
    let resource = match bridge_target.as_ref() {
        Some(target) => match target.approval_resource(name, def) {
            Ok(resource) => Some(resource),
            Err(error) => return interp.err_at(ctx, def.span, "BridgeDefinitionError", &error),
        },
        None => None,
    };
    let scope = bridge_target
        .as_ref()
        .and_then(|target| target.effect_scope(name));
    interp.journal.record(
        "extern.call",
        &[
            ("fn", name.to_string()),
            ("arity", params.len().to_string()),
            (
                "resource",
                resource.clone().unwrap_or_else(|| format!("ported:{name}")),
            ),
        ],
    );
    if let (Some(scope), Some(resource)) = (scope.as_deref(), resource.as_deref()) {
        interp.check_effect_op_scoped_resource(ctx, def.span, "ffi.call", scope, resource)?;
    }
    if let Some(target) = bridge_target.as_ref() {
        if let Some(res) = interp.call_bridge(ctx, target, name, params, def) {
            return res;
        }
    }

    if let Some(target) = bridge_target {
        interp.journal.record(
            "extern.unavailable",
            &[
                ("fn", name.to_string()),
                ("implementation", target.mode.clone()),
            ],
        );
        return interp.err_at(
            ctx,
            def.span,
            "BridgeError",
            &format!(
                "bridge {} adapter for {name} is unavailable or unsupported; install and configure its runtime, or use a supported live bridge mode (Sema never synthesizes foreign results)",
                target.mode
            ),
        );
    }

    if let Some(source) = &def.from {
        interp.journal.record(
            "extern.unavailable",
            &[
                ("fn", name.to_string()),
                ("implementation", "ported".to_string()),
                ("source", source.clone()),
            ],
        );
        return interp.err_at(
            ctx,
            def.span,
            "PortedError",
            &format!(
                "ported def {name} from {source:?} has no admitted translation or live adapter; run the deterministic port and differential-verification gate, or replace it with a supported bridge (Sema never synthesizes ported results)"
            ),
        );
    }

    interp.err_at(
        ctx,
        def.span,
        "NativeDispatchError",
        &format!("foreign declaration {name} has no implementation identity"),
    )
}
