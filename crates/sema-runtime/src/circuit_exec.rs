//! Circuit call boundary: durable ownership plus aggregate nested budgets.

use std::rc::Rc;

use sema_core::span::Span;

use crate::circuit::{budget, CircuitFrame};
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{CircuitVal, FnVal, Value};

impl Interp {
    pub(crate) fn call_circuit_value(
        &mut self,
        _ctx: &Ctx,
        circuit: &Rc<CircuitVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        _span: Span,
    ) -> ExecResult<Value> {
        let def = circuit.decl.callable.clone();
        let fnval = FnVal {
            def: Rc::new(def.clone()),
            module: circuit.module.clone(),
            captured: None,
        };
        if !self.circuit_stack.is_empty() {
            self.push_circuit_budget(&def);
            let mut result = self.call_fn(&fnval, args, kwargs, Vec::new());
            let budget_error = self.budget_exceeded();
            self.budget_stack.pop();
            if let Some(reason) = budget_error {
                result = self.err_at(
                    &self.ctx(&circuit.module),
                    def.span,
                    "BudgetExceeded",
                    &reason,
                );
            }
            return result;
        }
        let frame = CircuitFrame::start(&self.root, &def)
            .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?;
        self.journal.record(
            "circuit.run",
            &[
                ("run_id", frame.run_id.clone()),
                ("circuit", frame.symbol.clone()),
            ],
        );
        self.circuit_stack.push(frame);
        self.push_circuit_budget(&def);
        let mut result = self.call_fn(&fnval, args, kwargs, Vec::new());
        let budget_error = self.budget_exceeded();
        self.budget_stack.pop();
        if let Some(reason) = budget_error {
            result = self.err_at(
                &self.ctx(&circuit.module),
                def.span,
                "BudgetExceeded",
                &reason,
            );
        }
        let mut frame = self.circuit_stack.pop().expect("circuit frame was pushed");
        let (status, reason) = match &result {
            Ok(_) => ("complete", String::new()),
            Err(Flow::Error(error)) if error.message().contains("NeedsReconciliation") => {
                ("suspended", error.message())
            }
            Err(Flow::Error(error)) => ("failed", error.message()),
            Err(_) => ("failed", "non-local control flow".to_string()),
        };
        frame
            .finish(status, &reason)
            .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?;
        result
    }

    fn push_circuit_budget(&mut self, def: &sema_core::ast::FnDef) {
        self.budget_stack.push(crate::interp::BudgetFrame {
            acc: Interp::new_usage_acc(),
            cap_tokens: budget(def, "tokens").map(|value| value as i64),
            cap_calls: budget(def, "model_calls").map(|value| value as i64),
        });
    }
}
