//! Governed dynamic-agent admission. `Agent.build(spec, under=envelope)` is a
//! validator, not a capability mint: models, tools, types, policies, and budgets
//! are intersected with the explicit envelope and failures are loud.

use std::rc::Rc;

use sema_core::ast::*;
use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::*;

impl Interp {
    pub(crate) fn agent_build(
        &mut self,
        ctx: &Ctx,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let Some(Value::Struct(spec)) = args.first() else {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "Agent.build expects an AgentSpec value",
            );
        };
        let envelope = kwargs
            .iter()
            .find(|(name, _)| name == "under")
            .map(|(_, value)| value)
            .or_else(|| args.get(1));
        let Some(Value::Struct(envelope)) = envelope else {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "Agent.build requires `under=AgentEnvelope(...)`",
            );
        };
        if spec.ty != "AgentSpec" || envelope.ty != "AgentEnvelope" {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "Agent.build requires AgentSpec under AgentEnvelope",
            );
        }

        let name = text_field(spec, "name")?;
        if !valid_name(&name) {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "generated agent name must be a SEMA identifier",
            );
        }
        let input_type = text_field(spec, "input_type")?;
        let output_type = text_field(spec, "output_type")?;
        if input_type != text_field(envelope, "input_type")?
            || output_type != text_field(envelope, "output_type")?
        {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "generated agent I/O types do not match the envelope",
            );
        }
        let sem = text_field(spec, "sem")?;
        if sem.trim().is_empty() {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "generated agent needs a role-aware `sem` instruction",
            );
        }
        let model = text_field(spec, "model")?;
        let allowed_models = string_list(field(envelope, "allowed_models")?);
        if !allowed_models.iter().any(|allowed| allowed == &model) {
            return self.err_at(
                ctx,
                span,
                "Denied",
                &format!("model `{model}` is outside the agent envelope"),
            );
        }
        let selected_tools = value_list(field(spec, "tools")?);
        let allowed_tools = value_list(field(envelope, "tools")?);
        if selected_tools
            .iter()
            .any(|tool| !contains_tool(&allowed_tools, tool))
        {
            return self.err_at(
                ctx,
                span,
                "Denied",
                "generated agent selected a tool outside the delegated pool",
            );
        }
        if selected_tools
            .iter()
            .any(|tool| !matches!(tool, Value::Fn(_)))
        {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "generated agent tools must be ordinary SEMA functions",
            );
        }
        // One budget vocabulary (§5.54): the spec's `Budget` must sit inside
        // the envelope's on every key the envelope caps.
        let spec_budget =
            crate::budget::record_budget(&field(spec, "budget")?).map_err(|message| {
                crate::errors::Flow::Error(crate::errors::RtError::new("AgentSpecError", message))
            })?;
        let envelope_budget =
            crate::budget::record_budget(&field(envelope, "budget")?).map_err(|message| {
                crate::errors::Flow::Error(crate::errors::RtError::new("AgentSpecError", message))
            })?;
        if let Err(reason) = spec_budget.within(&envelope_budget) {
            return self.err_at(
                ctx,
                span,
                "Denied",
                &format!("generated agent budget exceeds its envelope: {reason}"),
            );
        }
        let completion = text_field(spec, "completion")?;
        if !matches!(completion.as_str(), "contract" | "non_empty") {
            return self.err_at(
                ctx,
                span,
                "AgentSpecError",
                "completion must be `contract` or `non_empty`",
            );
        }
        let tool_names = selected_tools
            .iter()
            .filter_map(|tool| match tool {
                Value::Fn(function) => Some(format!("{}::{}", function.module, function.def.name)),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(",");
        let semantic_source = format!(
            "{name}|{input_type}|{output_type}|{sem}|{model}|{tool_names}|{completion}|{spec_budget:?}"
        );
        let semantic_identity = crate::observation::sha256_hex(semantic_source.as_bytes());

        let dummy = Span::dummy();
        let tools_name = Expr {
            span: dummy,
            kind: ExprKind::Name("tools".to_string()),
        };
        let dynamic_name = Expr {
            span: dummy,
            kind: ExprKind::Name("__agent_tools".to_string()),
        };
        let body = vec![
            Stmt {
                span: dummy,
                kind: StmtKind::Sem {
                    target: None,
                    text: sem,
                },
            },
            Stmt {
                span: dummy,
                kind: StmtKind::Directive {
                    name: Directive::Use,
                    args: vec![tools_name, dynamic_name],
                    kwargs: Vec::new(),
                    body: None,
                },
            },
            Stmt {
                span: dummy,
                kind: StmtKind::Directive {
                    name: Directive::Budget,
                    args: Vec::new(),
                    kwargs: spec_budget.clause_kwargs(),
                    body: None,
                },
            },
        ];
        let callable = FnDef {
            span,
            decorators: Vec::new(),
            pub_: false,
            simulate: false,
            stream: false,
            mut_: false,
            name,
            type_params: Vec::new(),
            params: vec![Param {
                span,
                name: "input".to_string(),
                ty: Some(named_type(&input_type, span)),
                default: None,
                kind: ParamKind::Normal,
            }],
            ret: Some(named_type(&output_type, span)),
            effects: EffectRow::Inferred,
            by: Some(Expr {
                span,
                kind: ExprKind::Name(model),
            }),
            from: None,
            body,
            sig_only: false,
        };
        self.journal.decision(
            "agent.spec.admitted",
            &[
                ("agent", callable.name.clone()),
                ("trust", "validated".to_string()),
            ],
        );
        Ok(Value::Agent(Rc::new(AgentVal {
            decl: Rc::new(AgentDecl { callable }),
            module: ctx.module.clone(),
            dynamic_tools: selected_tools,
            policies: self.policies.clone(),
            completion,
            envelope_admitted: true,
            semantic_identity,
        })))
    }
}

fn field<'a>(value: &'a StructVal, name: &str) -> Result<Value, crate::errors::Flow> {
    value.fields.borrow().get(name).cloned().ok_or_else(|| {
        crate::errors::Flow::Error(crate::errors::RtError::new(
            "AgentSpecError",
            format!("missing field `{name}`"),
        ))
    })
}

fn text_field(value: &StructVal, name: &str) -> Result<String, crate::errors::Flow> {
    match field(value, name)? {
        Value::Str(text) => Ok(text.to_string()),
        _ => Err(crate::errors::Flow::Error(crate::errors::RtError::new(
            "AgentSpecError",
            format!("field `{name}` must be str"),
        ))),
    }
}

fn value_list(value: Value) -> Vec<Value> {
    match value {
        Value::List(items) => items.borrow().clone(),
        Value::Tuple(items) => items.to_vec(),
        Value::None => Vec::new(),
        other => vec![other],
    }
}

fn string_list(value: Value) -> Vec<String> {
    value_list(value)
        .into_iter()
        .filter_map(|item| match item {
            Value::Str(text) => Some(text.to_string()),
            _ => None,
        })
        .collect()
}

fn contains_tool(pool: &[Value], selected: &Value) -> bool {
    match selected {
        Value::Fn(selected) => pool.iter().any(
            |tool| matches!(tool, Value::Fn(allowed) if allowed.def.name == selected.def.name),
        ),
        _ => false,
    }
}

fn named_type(name: &str, span: Span) -> Type {
    Type {
        span,
        kind: TypeKind::Named {
            path: vec![name.to_string()],
            args: Vec::new(),
        },
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && chars.all(|char_| char_ == '_' || char_.is_ascii_alphanumeric())
}
