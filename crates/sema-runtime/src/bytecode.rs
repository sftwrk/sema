//! An opt-in bytecode VM for hot functions (LANGUAGE §5.36).
//!
//! The tree-walker is the reference semantics and the default. This module adds
//! a second execution path: compile a function body to a flat instruction
//! stream with **slot-resolved locals** (array index, no hashing) and run it in
//! a tight stack-machine loop. Compilation is *best-effort and safe*: any
//! construct the compiler doesn't handle makes `try_compile` return `None`, and
//! that function transparently runs on the tree-walker instead. All value
//! operations (binops, calls, attribute/index access, iteration) delegate to
//! the same `Interp` helpers the tree-walker uses, so results are identical —
//! the VM only removes interpreter overhead (name hashing, AST match dispatch,
//! per-call scope allocation), never changes behaviour.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use num_bigint::BigInt;
use sema_core::ast::*;
use sema_core::span::Span;

use crate::circuit_exec::CircuitDecisionObservation;
use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{lit_value, Ctx, Interp};
use crate::value::{BoundVal, TensorDType, Value};

/// A compiled function body.
pub struct Chunk {
    code: Vec<Op>,
    consts: Vec<Value>,
    names: Vec<String>,
    annotations: Vec<Type>,
    n_slots: usize,
    param_slots: Vec<(String, u16)>,
}
#[derive(Clone)]
pub(crate) enum CachedChunk {
    Bytecode(Rc<Chunk>),
    InterpreterOnly(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionEngine {
    Bytecode,
    TreeWalker,
    Model,
    Foreign,
}

impl ExecutionEngine {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bytecode => "bytecode",
            Self::TreeWalker => "tree-walker",
            Self::Model => "model",
            Self::Foreign => "foreign",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionExecutionCoverage {
    pub module: String,
    pub function: String,
    pub bytecode_calls: u64,
    pub tree_walker_calls: u64,
    /// Tree-walker dispatches with an actual VM fallback reason at dispatch time.
    /// Excludes initialization work performed before VM selection.
    pub vm_fallback_calls: u64,
    pub model_calls: u64,
    pub foreign_calls: u64,
    pub interpreter_only_reason: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecutionCoverage {
    pub vm_requested: bool,
    pub bytecode_calls: u64,
    pub tree_walker_calls: u64,
    pub model_calls: u64,
    pub foreign_calls: u64,
    pub functions: Vec<FunctionExecutionCoverage>,
}

impl ExecutionCoverage {
    pub fn summary(&self) -> String {
        format!(
            "vm_requested={} bytecode={} tree_walker={} model={} foreign={}",
            self.vm_requested,
            self.bytecode_calls,
            self.tree_walker_calls,
            self.model_calls,
            self.foreign_calls
        )
    }

    pub fn interpreter_only_constructs(&self) -> String {
        let mut counts = std::collections::BTreeMap::new();
        for function in &self.functions {
            if let Some(reason) = &function.interpreter_only_reason {
                *counts.entry(reason.as_str()).or_insert(0u64) += function.vm_fallback_calls;
            }
        }
        counts
            .into_iter()
            .map(|(reason, calls)| format!("{reason}:{calls}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmConstructCoverage {
    pub construct: &'static str,
    pub execution: &'static str,
    pub note: &'static str,
}

pub fn vm_construct_coverage() -> &'static [VmConstructCoverage] {
    VM_CONSTRUCT_COVERAGE
}

const VM_CONSTRUCT_COVERAGE: &[VmConstructCoverage] = &[
    vm_bytecode("statement.pass"),
    vm_bytecode("statement.expression"),
    vm_bytecode("statement.return"),
    vm_bytecode("statement.assign.name"),
    vm_bytecode("statement.assign.index"),
    vm_bytecode("statement.if"),
    vm_bytecode("statement.while"),
    vm_bytecode("statement.for.bind-or-wildcard"),
    vm_bytecode("statement.break"),
    vm_bytecode("statement.continue"),
    vm_tree(
        "statement.assign.attribute",
        "assignment target needs object mutation semantics",
    ),
    vm_tree(
        "statement.assign.pattern",
        "pattern binding remains interpreter-owned",
    ),
    vm_tree("statement.yield", "stream frames remain interpreter-owned"),
    vm_tree(
        "statement.loop_until",
        "bounded-loop accounting remains interpreter-owned",
    ),
    vm_tree(
        "statement.match",
        "pattern binding remains interpreter-owned",
    ),
    vm_tree(
        "statement.with",
        "dynamic scope ownership remains interpreter-owned",
    ),
    vm_tree(
        "statement.expect",
        "typed exception arms remain interpreter-owned",
    ),
    vm_tree(
        "statement.emit",
        "event production remains interpreter-owned",
    ),
    vm_tree(
        "statement.contract",
        "contract scheduling remains interpreter-owned",
    ),
    vm_tree(
        "statement.sem",
        "semantic descriptors remain interpreter-owned",
    ),
    vm_tree(
        "statement.breakpoint",
        "debug suspension remains interpreter-owned",
    ),
    vm_tree(
        "statement.equation",
        "equation bridge remains interpreter-owned",
    ),
    vm_tree("statement.field", "declaration-only construct"),
    vm_tree(
        "statement.def",
        "nested declaration binding remains interpreter-owned",
    ),
    vm_tree("statement.foreign", "foreign source is never bytecode"),
    vm_tree(
        "statement.directive",
        "directive semantics remain interpreter-owned",
    ),
    vm_bytecode("expression.literal"),
    vm_bytecode("expression.name"),
    vm_bytecode("expression.list-without-spread"),
    vm_bytecode("expression.tuple"),
    vm_bytecode("expression.set-without-spread"),
    vm_bytecode("expression.dict"),
    vm_bytecode("expression.attribute"),
    vm_bytecode("expression.index"),
    vm_bytecode("expression.call-without-spread"),
    vm_bytecode("expression.unary.not-or-neg"),
    vm_bytecode("expression.binary"),
    vm_tree(
        "expression.fstring",
        "template rendering remains interpreter-owned",
    ),
    vm_tree(
        "expression.sql",
        "SQL template values remain interpreter-owned",
    ),
    vm_tree(
        "expression.slice",
        "slice normalization remains interpreter-owned",
    ),
    vm_tree(
        "expression.sim",
        "semantic comparison remains interpreter-owned",
    ),
    vm_tree(
        "expression.tap",
        "collector side effects remain interpreter-owned",
    ),
    vm_tree(
        "expression.try",
        "flow propagation remains interpreter-owned",
    ),
    vm_tree(
        "expression.conditional",
        "conditional expressions remain interpreter-owned",
    ),
    vm_tree(
        "expression.is",
        "runtime conformance checks remain interpreter-owned",
    ),
    vm_tree(
        "expression.lambda",
        "closure capture remains interpreter-owned",
    ),
    vm_tree(
        "expression.parallel",
        "scheduler ownership remains interpreter-owned",
    ),
    vm_tree(
        "expression.parallel_comprehension",
        "scheduler ownership remains interpreter-owned",
    ),
    vm_tree(
        "expression.comprehension",
        "pattern scopes remain interpreter-owned",
    ),
    vm_tree(
        "expression.spawn",
        "task scheduling remains interpreter-owned",
    ),
    vm_tree(
        "expression.validate",
        "contract scope remains interpreter-owned",
    ),
    vm_tree(
        "expression.semantics",
        "model-backed semantics remain interpreter-owned",
    ),
    vm_tree(
        "expression.inject",
        "dependency injection remains interpreter-owned",
    ),
    vm_tree(
        "expression.spread",
        "spread flattening remains interpreter-owned",
    ),
    vm_tree(
        "expression.semantic_index",
        "model-backed lookup remains interpreter-owned",
    ),
    vm_tree(
        "expression.unary.truth-semantic-bitwise",
        "non-boolean unary dispatch remains interpreter-owned",
    ),
];

const fn vm_bytecode(construct: &'static str) -> VmConstructCoverage {
    VmConstructCoverage {
        construct,
        execution: "bytecode",
        note: "",
    }
}

const fn vm_tree(construct: &'static str, note: &'static str) -> VmConstructCoverage {
    VmConstructCoverage {
        construct,
        execution: "interpreter-only",
        note,
    }
}
#[derive(Default)]
pub(crate) struct ExecutionCounters {
    functions: HashMap<usize, FunctionExecutionCoverage>,
}

impl ExecutionCounters {
    pub(crate) fn record(
        &mut self,
        key: usize,
        module: &str,
        function: &str,
        engine: ExecutionEngine,
        interpreter_only_reason: Option<&'static str>,
    ) {
        let entry = self
            .functions
            .entry(key)
            .or_insert_with(|| FunctionExecutionCoverage {
                module: module.to_string(),
                function: function.to_string(),
                bytecode_calls: 0,
                tree_walker_calls: 0,
                vm_fallback_calls: 0,
                model_calls: 0,
                foreign_calls: 0,
                interpreter_only_reason: interpreter_only_reason.map(str::to_string),
            });
        if entry.interpreter_only_reason.is_none() {
            entry.interpreter_only_reason = interpreter_only_reason.map(str::to_string);
        }
        let calls = match engine {
            ExecutionEngine::Bytecode => &mut entry.bytecode_calls,
            ExecutionEngine::TreeWalker => {
                if interpreter_only_reason.is_some() {
                    entry.vm_fallback_calls = entry.vm_fallback_calls.saturating_add(1);
                }
                &mut entry.tree_walker_calls
            }
            ExecutionEngine::Model => &mut entry.model_calls,
            ExecutionEngine::Foreign => &mut entry.foreign_calls,
        };
        *calls = calls.saturating_add(1);
    }

    pub(crate) fn snapshot(&self, vm_requested: bool) -> ExecutionCoverage {
        let mut functions = self.functions.values().cloned().collect::<Vec<_>>();
        functions.sort_by(|left, right| {
            (&left.module, &left.function).cmp(&(&right.module, &right.function))
        });
        ExecutionCoverage {
            vm_requested,
            bytecode_calls: functions
                .iter()
                .map(|function| function.bytecode_calls)
                .sum(),
            tree_walker_calls: functions
                .iter()
                .map(|function| function.tree_walker_calls)
                .sum(),
            model_calls: functions.iter().map(|function| function.model_calls).sum(),
            foreign_calls: functions
                .iter()
                .map(|function| function.foreign_calls)
                .sum(),
            functions,
        }
    }
}

#[derive(Clone)]
enum Op {
    ConstNone,
    Const(u32),
    LoadSlot(u16),
    StoreSlot(u16),
    CoerceAnnotation(u32),
    LoadGlobal(u32),
    /// Load a name in *call* position, resolved via the tree-walker's
    /// `lookup_callee` (methods/prelude; an undefined callee is a loud NameError).
    LoadCallee(u32, Span),
    Pop,
    Not,
    Neg,
    Bin(BinOp),
    BuildList(u32),
    BuildTuple(u32),
    BuildSet(u32),
    BuildDict(u32),
    Index,
    StoreIndex,
    GetAttr(u32),
    Call(u16, Span),
    CallKw(u16, u32, Span), // argc, kwnames const index (Tuple of Str)
    CallMethod(u32, u16, Span),
    CallMethodKw(u32, u16, u32, Span),
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    BeginDecision(Span),
    ObserveDecision(Span, &'static str),
    ObserveDecisionArm(Span, &'static str, u32),
    /// Reserve a loop decision (`while`/`for`) before its guard or iterable
    /// evaluates; paired 1:1 with `ObserveLoopExit` by compilation structure.
    BeginLoopDecision(Span, &'static str),
    /// One admitted iteration on the innermost open loop decision.
    CountLoopIteration,
    /// Terminally record the innermost open loop decision with this
    /// disposition and its admitted-iteration count.
    ObserveLoopExit(&'static str),
    GetIter,
    Len,
    Return,
    ReturnNone,
}

// ---- compiler -------------------------------------------------------------

struct Compiler {
    code: Vec<Op>,
    consts: Vec<Value>,
    names: Vec<String>,
    annotations: Vec<Type>,
    locals: HashMap<String, u16>,
    next_slot: u16,
    loops: Vec<LoopCtx>,
}

struct LoopCtx {
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
}

struct Unsupported(&'static str);
type CR<T> = Result<T, Unsupported>;

pub(crate) enum CompileOutcome {
    Bytecode(Chunk),
    InterpreterOnly(&'static str),
}

/// Compile a function or return the exact construct that keeps it on the
/// tree-walker. This outcome is the runtime coverage source of truth.
pub(crate) fn try_compile(def: &FnDef, is_global: &dyn Fn(&str) -> bool) -> CompileOutcome {
    if def.simulate {
        return CompileOutcome::InterpreterOnly("function.simulate");
    }
    if def.stream {
        return CompileOutcome::InterpreterOnly("function.stream");
    }
    if def.sig_only {
        return CompileOutcome::InterpreterOnly("function.signature-only");
    }
    if def
        .params
        .iter()
        .any(|parameter| !matches!(parameter.kind, ParamKind::Normal))
    {
        return CompileOutcome::InterpreterOnly("function.non-normal-parameter");
    }
    // A name assigned anywhere in the body is a local unless it shadows a global
    // (writing a global needs different semantics, so classify rather than race).
    let mut assigned: HashSet<String> = HashSet::new();
    for statement in &def.body {
        collect_assigned(statement, &mut assigned);
    }
    if assigned.iter().any(|name| is_global(name)) {
        return CompileOutcome::InterpreterOnly("statement.assign.global");
    }

    let mut compiler = Compiler {
        code: Vec::new(),
        consts: Vec::new(),
        names: Vec::new(),
        annotations: Vec::new(),
        locals: HashMap::new(),
        next_slot: 0,
        loops: Vec::new(),
    };
    let mut param_slots = Vec::new();
    for parameter in &def.params {
        let slot = compiler.local_slot(&parameter.name);
        param_slots.push((parameter.name.clone(), slot));
    }
    if let Err(Unsupported(reason)) = compiler.block(&def.body) {
        return CompileOutcome::InterpreterOnly(reason);
    }
    compiler.code.push(Op::ReturnNone);
    CompileOutcome::Bytecode(Chunk {
        code: compiler.code,
        consts: compiler.consts,
        names: compiler.names,
        annotations: compiler.annotations,
        n_slots: compiler.next_slot as usize,
        param_slots,
    })
}

fn collect_assigned(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::Assign {
            target: AssignTarget::Name(n),
            ..
        } => {
            out.insert(n.clone());
        }
        StmtKind::For { pattern, body, .. } => {
            if let PatternKind::Bind(n) = &pattern.kind {
                out.insert(n.clone());
            }
            for st in body {
                collect_assigned(st, out);
            }
        }
        StmtKind::If { arms, else_ } => {
            for (_, b) in arms {
                for st in b {
                    collect_assigned(st, out);
                }
            }
            if let Some(b) = else_ {
                for st in b {
                    collect_assigned(st, out);
                }
            }
        }
        StmtKind::While { body, .. } => {
            for st in body {
                collect_assigned(st, out);
            }
        }
        _ => {}
    }
}
fn unsupported_statement(kind: &StmtKind) -> &'static str {
    match kind {
        StmtKind::Expr(_) => "statement.expression",
        StmtKind::Assign { target, .. } => match target {
            AssignTarget::Name(_) => "statement.assign.name",
            AssignTarget::Expr(_) => "statement.assign.attribute",
            AssignTarget::Pattern(_) => "statement.assign.pattern",
        },
        StmtKind::Return(_) => "statement.return",
        StmtKind::Yield(_) => "statement.yield",
        StmtKind::Pass => "statement.pass",
        StmtKind::Break => "statement.break",
        StmtKind::Continue => "statement.continue",
        StmtKind::If { .. } => "statement.if",
        StmtKind::While { .. } => "statement.while",
        StmtKind::LoopUntil { .. } => "statement.loop_until",
        StmtKind::For { .. } => "statement.for.pattern",
        StmtKind::Match { .. } => "statement.match",
        StmtKind::With { .. } => "statement.with",
        StmtKind::Expect { .. } => "statement.expect",
        StmtKind::Emit { .. } => "statement.emit",
        StmtKind::Require(_)
        | StmtKind::Ensure(_)
        | StmtKind::Invariant(_)
        | StmtKind::Check(_) => "statement.contract",
        StmtKind::Sem { .. } => "statement.sem",
        StmtKind::Breakpoint { .. } => "statement.breakpoint",
        StmtKind::EquationBlock(_) => "statement.equation",
        StmtKind::Field(_) => "statement.field",
        StmtKind::Def(_) => "statement.def",
        StmtKind::Foreign { .. } => "statement.foreign",
        StmtKind::Directive { .. } => "statement.directive",
    }
}

fn unsupported_expression(kind: &ExprKind) -> &'static str {
    match kind {
        ExprKind::Lit(_) => "expression.literal",
        ExprKind::Name(_) => "expression.name",
        ExprKind::FString(_) => "expression.fstring",
        ExprKind::SqlString(_) => "expression.sql",
        ExprKind::List(_) => "expression.list-without-spread",
        ExprKind::Tuple(_) => "expression.tuple",
        ExprKind::Dict(_) => "expression.dict",
        ExprKind::Set(_) => "expression.set-without-spread",
        ExprKind::Attr { .. } => "expression.attribute",
        ExprKind::Index { .. } => "expression.index",
        ExprKind::Slice { .. } => "expression.slice",
        ExprKind::Call { .. } => "expression.call-without-spread",
        ExprKind::Unary { .. } => "expression.unary.truth-semantic-bitwise",
        ExprKind::Binary { .. } => "expression.binary",
        ExprKind::Sim { .. } => "expression.sim",
        ExprKind::Tap { .. } => "expression.tap",
        ExprKind::Try(_) => "expression.try",
        ExprKind::Cond { .. } => "expression.conditional",
        ExprKind::Is { .. } => "expression.is",
        ExprKind::Lambda { .. } => "expression.lambda",
        ExprKind::Parallel { .. } => "expression.parallel",
        ExprKind::ParallelComprehension(_) => "expression.parallel_comprehension",
        ExprKind::Comprehension { .. } => "expression.comprehension",
        ExprKind::Spawn(_) => "expression.spawn",
        ExprKind::Validate { .. } => "expression.validate",
        ExprKind::Semantics(_) => "expression.semantics",
        ExprKind::Inject { .. } => "expression.inject",
        ExprKind::Spread(_) => "expression.spread",
        ExprKind::SemIndex { .. } => "expression.semantic_index",
    }
}

impl Compiler {
    fn local_slot(&mut self, name: &str) -> u16 {
        if let Some(&s) = self.locals.get(name) {
            return s;
        }
        let s = self.next_slot;
        self.next_slot += 1;
        self.locals.insert(name.to_string(), s);
        s
    }

    fn temp_slot(&mut self) -> u16 {
        let s = self.next_slot;
        self.next_slot += 1;
        s
    }

    fn konst(&mut self, v: Value) -> u32 {
        let i = self.consts.len() as u32;
        self.consts.push(v);
        i
    }

    fn name_idx(&mut self, n: &str) -> u32 {
        if let Some(i) = self.names.iter().position(|x| x == n) {
            return i as u32;
        }
        let i = self.names.len() as u32;
        self.names.push(n.to_string());
        i
    }

    fn block(&mut self, body: &Block) -> CR<()> {
        for s in body {
            self.stmt(s)?;
        }
        Ok(())
    }

    fn assignment_value(&mut self, value: &Expr, annotation: Option<&Type>) -> CR<()> {
        self.expr(value)?;
        if let Some(annotation) = annotation {
            let index = self.annotations.len() as u32;
            self.annotations.push(annotation.clone());
            self.code.push(Op::CoerceAnnotation(index));
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> CR<()> {
        match &s.kind {
            StmtKind::Pass => Ok(()),
            StmtKind::Expr(e) => {
                self.expr(e)?;
                self.code.push(Op::Pop);
                Ok(())
            }
            StmtKind::Return(e) => {
                match e {
                    Some(e) => {
                        self.expr(e)?;
                        self.code.push(Op::Return);
                    }
                    None => self.code.push(Op::ReturnNone),
                }
                Ok(())
            }
            StmtKind::Assign {
                target, ty, value, ..
            } => {
                match target {
                    AssignTarget::Name(n) => {
                        self.assignment_value(value, ty.as_ref())?;
                        let slot = self.local_slot(n);
                        self.code.push(Op::StoreSlot(slot));
                        Ok(())
                    }
                    AssignTarget::Expr(e) => match &e.kind {
                        ExprKind::Index { obj, index } => {
                            // Coerce before evaluating the target, as the tree walker does.
                            self.assignment_value(value, ty.as_ref())?;
                            self.expr(obj)?;
                            self.expr(index)?;
                            self.code.push(Op::StoreIndex);
                            Ok(())
                        }
                        _ => Err(Unsupported("statement.assign.attribute")),
                    },
                    AssignTarget::Pattern(_) => Err(Unsupported("statement.assign.pattern")),
                }
            }
            StmtKind::If { arms, else_ } => {
                let mut end_jumps = Vec::new();
                self.code.push(Op::BeginDecision(s.span));
                for (arm_index, (cond, body)) in arms.iter().enumerate() {
                    let arm_index = u32::try_from(arm_index)
                        .map_err(|_| Unsupported("statement.if.arm-count"))?;
                    self.expr(cond)?;
                    let jf = self.emit_jump(Op::JumpIfFalse(0));
                    self.code
                        .push(Op::ObserveDecisionArm(s.span, "if", arm_index));
                    self.block(body)?;
                    end_jumps.push(self.emit_jump(Op::Jump(0)));
                    self.patch(jf);
                }
                if let Some(body) = else_ {
                    self.code.push(Op::ObserveDecision(s.span, "if.else"));
                    self.block(body)?;
                } else {
                    self.code.push(Op::ObserveDecision(s.span, "if.none"));
                }
                for j in end_jumps {
                    self.patch(j);
                }
                Ok(())
            }
            StmtKind::While { cond, body } => {
                // Reserve before the first guard evaluation, exactly like the
                // tree-walker; the count op sits on the guard-true edge.
                self.code.push(Op::BeginLoopDecision(s.span, "while"));
                let top = self.code.len();
                self.expr(cond)?;
                let jf = self.emit_jump(Op::JumpIfFalse(0));
                self.code.push(Op::CountLoopIteration);
                self.loops.push(LoopCtx {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                self.block(body)?;
                let lc = self.loops.pop().unwrap();
                for j in lc.continue_jumps {
                    self.patch_to(j, top);
                }
                self.code.push(Op::Jump(top as u32));
                self.patch(jf);
                self.code.push(Op::ObserveLoopExit("exit"));
                if !lc.break_jumps.is_empty() {
                    let done = self.emit_jump(Op::Jump(0));
                    for j in lc.break_jumps {
                        self.patch(j);
                    }
                    self.code.push(Op::ObserveLoopExit("break"));
                    self.patch(done);
                }
                Ok(())
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                let var = match &pattern.kind {
                    PatternKind::Bind(name) => Some(name.as_str()),
                    PatternKind::Wildcard => None,
                    _ => return Err(Unsupported("statement.for.pattern")),
                };
                // Reserve before the iterable (the loop's scrutinee) evaluates.
                self.code.push(Op::BeginLoopDecision(s.span, "for"));
                self.expr(iter)?;
                self.code.push(Op::GetIter);
                let it_slot = self.temp_slot();
                self.code.push(Op::StoreSlot(it_slot));
                let idx_slot = self.temp_slot();
                let zero = self.konst(Value::Int(0));
                self.code.push(Op::Const(zero));
                self.code.push(Op::StoreSlot(idx_slot));
                let top = self.code.len();
                // idx < len(it)
                self.code.push(Op::LoadSlot(idx_slot));
                self.code.push(Op::LoadSlot(it_slot));
                self.code.push(Op::Len);
                self.code.push(Op::Bin(BinOp::Lt));
                let jf = self.emit_jump(Op::JumpIfFalse(0));
                // Bind patterns expose the element; wildcard patterns consume it
                // without creating an observable `_` local, matching bind_pattern.
                self.code.push(Op::LoadSlot(it_slot));
                self.code.push(Op::LoadSlot(idx_slot));
                self.code.push(Op::Index);
                if let Some(var) = var {
                    let var_slot = self.local_slot(var);
                    self.code.push(Op::StoreSlot(var_slot));
                } else {
                    self.code.push(Op::Pop);
                }
                self.code.push(Op::CountLoopIteration);
                self.loops.push(LoopCtx {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                self.block(body)?;
                let lc = self.loops.pop().unwrap();
                // continue target = increment
                let inc = self.code.len();
                for j in lc.continue_jumps {
                    self.patch_to(j, inc);
                }
                let one = self.konst(Value::Int(1));
                self.code.push(Op::LoadSlot(idx_slot));
                self.code.push(Op::Const(one));
                self.code.push(Op::Bin(BinOp::Add));
                self.code.push(Op::StoreSlot(idx_slot));
                self.code.push(Op::Jump(top as u32));
                self.patch(jf);
                self.code.push(Op::ObserveLoopExit("exit"));
                if !lc.break_jumps.is_empty() {
                    let done = self.emit_jump(Op::Jump(0));
                    for j in lc.break_jumps {
                        self.patch(j);
                    }
                    self.code.push(Op::ObserveLoopExit("break"));
                    self.patch(done);
                }
                Ok(())
            }
            StmtKind::Break => {
                let j = self.emit_jump(Op::Jump(0));
                self.loops
                    .last_mut()
                    .ok_or(Unsupported("statement.break.outside-loop"))?
                    .break_jumps
                    .push(j);
                Ok(())
            }
            StmtKind::Continue => {
                let j = self.emit_jump(Op::Jump(0));
                self.loops
                    .last_mut()
                    .ok_or(Unsupported("statement.continue.outside-loop"))?
                    .continue_jumps
                    .push(j);
                Ok(())
            }
            _ => Err(Unsupported(unsupported_statement(&s.kind))),
        }
    }

    fn expr(&mut self, e: &Expr) -> CR<()> {
        match &e.kind {
            ExprKind::Lit(Lit::NoneLit) => {
                self.code.push(Op::ConstNone);
                Ok(())
            }
            ExprKind::Lit(l) => {
                let k = self.konst(lit_value(l));
                self.code.push(Op::Const(k));
                Ok(())
            }
            ExprKind::Name(n) => {
                if let Some(&slot) = self.locals.get(n) {
                    self.code.push(Op::LoadSlot(slot));
                } else {
                    let idx = self.name_idx(n);
                    self.code.push(Op::LoadGlobal(idx));
                }
                Ok(())
            }
            ExprKind::List(items) => {
                for it in items {
                    if matches!(it.kind, ExprKind::Spread(_)) {
                        return Err(Unsupported("expression.spread"));
                    }
                    self.expr(it)?;
                }
                self.code.push(Op::BuildList(items.len() as u32));
                Ok(())
            }
            ExprKind::Tuple(items) => {
                for it in items {
                    self.expr(it)?;
                }
                self.code.push(Op::BuildTuple(items.len() as u32));
                Ok(())
            }
            ExprKind::Set(items) => {
                for it in items {
                    if matches!(it.kind, ExprKind::Spread(_)) {
                        return Err(Unsupported("expression.spread"));
                    }
                    self.expr(it)?;
                }
                self.code.push(Op::BuildSet(items.len() as u32));
                Ok(())
            }
            ExprKind::Dict(pairs) => {
                for (key, value) in pairs {
                    self.expr(key)?;
                    self.expr(value)?;
                }
                self.code.push(Op::BuildDict(pairs.len() as u32));
                Ok(())
            }
            ExprKind::Unary { op, expr } => {
                self.expr(expr)?;
                match op {
                    UnaryOp::Not => self.code.push(Op::Not),
                    UnaryOp::Neg => self.code.push(Op::Neg),
                    _ => return Err(Unsupported("expression.unary.truth-semantic-bitwise")),
                }
                Ok(())
            }
            ExprKind::Binary { op, left, right } => {
                match op {
                    // Short-circuit boolean ops → Bool(truthy), matching the
                    // tree-walker.
                    BinOp::And => {
                        self.expr(left)?;
                        let jf1 = self.emit_jump(Op::JumpIfFalse(0));
                        self.expr(right)?;
                        let jf2 = self.emit_jump(Op::JumpIfFalse(0));
                        let ktrue = self.konst(Value::Bool(true));
                        self.code.push(Op::Const(ktrue));
                        let jend = self.emit_jump(Op::Jump(0));
                        self.patch(jf1);
                        self.patch(jf2);
                        let kfalse = self.konst(Value::Bool(false));
                        self.code.push(Op::Const(kfalse));
                        self.patch(jend);
                        Ok(())
                    }
                    BinOp::Or => {
                        self.expr(left)?;
                        let jt1 = self.emit_jump(Op::JumpIfTrue(0));
                        self.expr(right)?;
                        let jt2 = self.emit_jump(Op::JumpIfTrue(0));
                        let kfalse = self.konst(Value::Bool(false));
                        self.code.push(Op::Const(kfalse));
                        let jend = self.emit_jump(Op::Jump(0));
                        self.patch(jt1);
                        self.patch(jt2);
                        let ktrue = self.konst(Value::Bool(true));
                        self.code.push(Op::Const(ktrue));
                        self.patch(jend);
                        Ok(())
                    }
                    _ => {
                        self.expr(left)?;
                        self.expr(right)?;
                        self.code.push(Op::Bin(*op));
                        Ok(())
                    }
                }
            }
            ExprKind::Index { obj, index } => {
                self.expr(obj)?;
                self.expr(index)?;
                self.code.push(Op::Index);
                Ok(())
            }
            ExprKind::Attr { obj, name } => {
                self.expr(obj)?;
                let idx = self.name_idx(name);
                self.code.push(Op::GetAttr(idx));
                Ok(())
            }
            ExprKind::Call { func, args } => self.call(func, args, e.span),
            _ => Err(Unsupported(unsupported_expression(&e.kind))),
        }
    }

    fn call(&mut self, func: &Expr, args: &CallArgs, span: Span) -> CR<()> {
        // Spread flattening remains interpreter-owned.
        if args
            .args
            .iter()
            .any(|argument| matches!(argument.kind, ExprKind::Spread(_)))
        {
            return Err(Unsupported("expression.spread"));
        }
        let argc = u16::try_from(args.args.len())
            .map_err(|_| Unsupported("expression.call.argument-count"))?;
        let has_kw = !args.kwargs.is_empty();
        let kw_const = if has_kw {
            let names: Vec<Value> = args
                .kwargs
                .iter()
                .map(|(k, _)| Value::str(k.clone()))
                .collect();
            Some(self.konst(Value::Tuple(Rc::new(names))))
        } else {
            None
        };

        // `obj.method(...)` → CallMethod (handles module namespaces + struct/
        // collection methods at runtime).
        if let ExprKind::Attr { obj, name } = &func.kind {
            self.expr(obj)?;
            for a in &args.args {
                self.expr(a)?;
            }
            for (_, v) in &args.kwargs {
                self.expr(v)?;
            }
            let nidx = self.name_idx(name);
            match kw_const {
                Some(kc) => self.code.push(Op::CallMethodKw(nidx, argc, kc, span)),
                None => self.code.push(Op::CallMethod(nidx, argc, span)),
            }
            return Ok(());
        }

        // A bare-name callee that isn't a local uses call-position resolution
        // (methods/prelude; an undefined callee is a loud NameError).
        match &func.kind {
            ExprKind::Name(n) if !self.locals.contains_key(n) => {
                let idx = self.name_idx(n);
                self.code.push(Op::LoadCallee(idx, func.span));
            }
            _ => self.expr(func)?,
        }
        for a in &args.args {
            self.expr(a)?;
        }
        for (_, v) in &args.kwargs {
            self.expr(v)?;
        }
        match kw_const {
            Some(kc) => self.code.push(Op::CallKw(argc, kc, span)),
            None => self.code.push(Op::Call(argc, span)),
        }
        Ok(())
    }

    fn emit_jump(&mut self, op: Op) -> usize {
        let pos = self.code.len();
        self.code.push(op);
        pos
    }

    fn patch(&mut self, pos: usize) {
        let target = self.code.len() as u32;
        self.patch_to(pos, target as usize);
    }

    fn patch_to(&mut self, pos: usize, target: usize) {
        let t = target as u32;
        self.code[pos] = match &self.code[pos] {
            Op::Jump(_) => Op::Jump(t),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(t),
            Op::JumpIfTrue(_) => Op::JumpIfTrue(t),
            other => other.clone(),
        };
    }
}

/// One open loop decision in a running chunk: strict compile-time pairing of
/// `BeginLoopDecision`/`ObserveLoopExit` keeps this stack aligned even when
/// the journal is off (`observation` is then `None` at zero recording cost).
struct VmLoopDecision {
    span: Span,
    kind: &'static str,
    admitted: u64,
    observation: Option<CircuitDecisionObservation>,
}
// ---- VM -------------------------------------------------------------------

impl Interp {
    /// Execute a compiled chunk. `ctx.env` already has the parameters bound
    /// (via `bind_params`); we seed the VM slots from those names, then run the
    /// stack machine. Globals resolve through `ctx` exactly like the tree-walker.
    pub(crate) fn run_chunk(&mut self, ctx: &Ctx, chunk: &Chunk, span: Span) -> ExecResult<Value> {
        let mut active_decision = None;
        let mut loop_decisions = Vec::new();
        let result =
            self.run_chunk_inner(ctx, chunk, span, &mut active_decision, &mut loop_decisions);
        if result.is_err() {
            if let Some((decision_span, observation)) = active_decision {
                self.record_circuit_decision(ctx, decision_span, "if.error", Some(observation))?;
            }
        }
        // `Op::Return` legitimately exits the dispatch loop with loop
        // decisions still open; errors unwind the same way. Close them
        // innermost-first with the real disposition, exactly as the
        // tree-walker records on its way out.
        let disposition = if result.is_err() { "error" } else { "return" };
        while let Some(entry) = loop_decisions.pop() {
            self.record_circuit_loop_decision(
                ctx,
                entry.span,
                entry.kind,
                disposition,
                entry.admitted,
                entry.observation,
            )?;
        }
        result
    }

    fn run_chunk_inner(
        &mut self,
        ctx: &Ctx,
        chunk: &Chunk,
        span: Span,
        active_decision: &mut Option<(Span, CircuitDecisionObservation)>,
        loop_decisions: &mut Vec<VmLoopDecision>,
    ) -> ExecResult<Value> {
        let mut slots: Vec<Value> = vec![Value::None; chunk.n_slots];
        for (name, slot) in &chunk.param_slots {
            if let Some(v) = ctx.env.get(name) {
                slots[*slot as usize] = v;
            }
        }
        let mut stack: Vec<Value> = Vec::with_capacity(16);
        let mut ip = 0usize;
        let code = &chunk.code;
        while ip < code.len() {
            let op = &code[ip];
            ip += 1;
            match op {
                Op::ConstNone => stack.push(Value::None),
                Op::Const(i) => stack.push(chunk.consts[*i as usize].clone()),
                Op::LoadSlot(s) => stack.push(slots[*s as usize].clone()),
                Op::StoreSlot(s) => {
                    slots[*s as usize] = stack.pop().unwrap();
                }
                Op::CoerceAnnotation(index) => {
                    let value = stack.pop().unwrap();
                    stack.push(
                        self.coerce_binding_annotation(value, &chunk.annotations[*index as usize])?,
                    );
                }
                Op::LoadGlobal(i) => {
                    let name = &chunk.names[*i as usize];
                    let v = self.lookup(ctx, name, span)?;
                    stack.push(v);
                }
                Op::LoadCallee(i, call_span) => {
                    let name = chunk.names[*i as usize].clone();
                    let v = self.lookup_callee(ctx, &name, *call_span)?;
                    stack.push(v);
                }
                Op::Pop => {
                    stack.pop();
                }
                Op::Not => {
                    let v = stack.pop().unwrap();
                    stack.push(Value::Bool(!self.checked_truth(ctx, span, &v)?));
                }
                Op::Neg => {
                    let v = stack.pop().unwrap();
                    let r = match v {
                        Value::Int(i) => match i.checked_neg() {
                            Some(value) => Value::Int(value),
                            None => match Value::integer(-BigInt::from(i)) {
                                Ok(value) => value,
                                Err(error) => {
                                    return self.err_at(
                                        ctx,
                                        span,
                                        "ResourceLimit",
                                        &error.to_string(),
                                    )
                                }
                            },
                        },
                        Value::BigInt(i) => match Value::integer(-(*i).clone()) {
                            Ok(value) => value,
                            Err(error) => {
                                return self.err_at(ctx, span, "ResourceLimit", &error.to_string())
                            }
                        },
                        Value::Rational(value) => match Value::rational_value(-(*value).clone()) {
                            Ok(value) => value,
                            Err(error) => {
                                return self.err_at(ctx, span, "ResourceLimit", &error.to_string())
                            }
                        },
                        Value::Float(f) => Value::Float(-f),
                        Value::Tensor(tensor) if tensor.dtype() == TensorDType::Complex => {
                            match crate::tensor::negate_complex_tensor(&tensor) {
                                Ok(value) => value,
                                Err(error) => return self.tensor_build_error(ctx, span, error),
                            }
                        }
                        Value::Domain(value) => match crate::domains::negate(&value) {
                            Ok(value) => value,
                            Err(error) => {
                                return self.err_at(ctx, span, error.kind, &error.message)
                            }
                        },
                        other => {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                &format!("cannot negate {}", other.type_name()),
                            )
                        }
                    };
                    stack.push(r);
                }
                Op::Bin(op) => {
                    let r = stack.pop().unwrap();
                    let l = stack.pop().unwrap();
                    // Fast path for same-type numeric operands (the hot case);
                    // anything else defers to binary_values for exact semantics.
                    if let Some(v) = fast_bin(*op, &l, &r) {
                        stack.push(v);
                    } else {
                        let v = self.binary_values(ctx, *op, l, r, span)?;
                        stack.push(v);
                    }
                }
                Op::BuildList(n) => {
                    let at = stack.len() - *n as usize;
                    let items = stack.split_off(at);
                    stack.push(Value::list(items));
                }
                Op::BuildTuple(n) => {
                    let at = stack.len() - *n as usize;
                    let items = stack.split_off(at);
                    stack.push(Value::tuple(items));
                }
                Op::BuildSet(n) => {
                    let at = stack.len() - *n as usize;
                    let items = stack.split_off(at);
                    match Value::finite_set(items) {
                        Ok(value) => stack.push(value),
                        Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                    }
                }
                Op::BuildDict(n) => {
                    let at = stack.len() - (*n as usize * 2);
                    let items = stack.split_off(at);
                    let mut map = DictVal::new();
                    for pair in items.chunks_exact(2) {
                        if let Err(error) = map.try_insert(pair[0].clone(), pair[1].clone()) {
                            return self.dict_key_error(ctx, span, error);
                        }
                    }
                    stack.push(Value::Dict(Rc::new(std::cell::RefCell::new(map))));
                }
                Op::Index => {
                    let idx = stack.pop().unwrap();
                    let base = stack.pop().unwrap();
                    let v = self.eval_index(ctx, &base, &idx, span)?;
                    stack.push(v);
                }
                Op::StoreIndex => {
                    let idx = stack.pop().unwrap();
                    let base = stack.pop().unwrap();
                    let val = stack.pop().unwrap();
                    self.vm_set_index(ctx, &base, &idx, val, span)?;
                }
                Op::GetAttr(i) => {
                    let base = stack.pop().unwrap();
                    let v = self.eval_attr(ctx, &base, &chunk.names[*i as usize], span)?;
                    stack.push(v);
                }
                Op::Call(argc, call_span) => {
                    let args = pop_args(&mut stack, *argc as usize);
                    let callee = stack.pop().unwrap();
                    let v = self.call_value(ctx, &callee, args, Vec::new(), *call_span)?;
                    stack.push(v);
                }
                Op::CallKw(argc, kc, call_span) => {
                    let (args, kwargs) =
                        pop_args_kw(&mut stack, *argc as usize, &chunk.consts[*kc as usize]);
                    let callee = stack.pop().unwrap();
                    let v = self.call_value(ctx, &callee, args, kwargs, *call_span)?;
                    stack.push(v);
                }
                Op::CallMethod(nidx, argc, call_span) => {
                    let args = pop_args(&mut stack, *argc as usize);
                    let recv = stack.pop().unwrap();
                    let v = self.vm_call_method(
                        ctx,
                        recv,
                        &chunk.names[*nidx as usize],
                        args,
                        Vec::new(),
                        *call_span,
                    )?;
                    stack.push(v);
                }
                Op::CallMethodKw(nidx, argc, kc, call_span) => {
                    let (args, kwargs) =
                        pop_args_kw(&mut stack, *argc as usize, &chunk.consts[*kc as usize]);
                    let recv = stack.pop().unwrap();
                    let v = self.vm_call_method(
                        ctx,
                        recv,
                        &chunk.names[*nidx as usize],
                        args,
                        kwargs,
                        *call_span,
                    )?;
                    stack.push(v);
                }
                Op::Jump(t) => ip = *t as usize,
                Op::JumpIfFalse(t) => {
                    let v = stack.pop().unwrap();
                    if !self.checked_truth(ctx, span, &v)? {
                        ip = *t as usize;
                    }
                }
                Op::JumpIfTrue(t) => {
                    let v = stack.pop().unwrap();
                    if self.checked_truth(ctx, span, &v)? {
                        ip = *t as usize;
                    }
                }
                Op::BeginDecision(decision_span) => {
                    *active_decision = self
                        .begin_circuit_decision(ctx, *decision_span)?
                        .map(|observation| (*decision_span, observation));
                }
                Op::ObserveDecision(decision_span, outcome) => {
                    let observation = active_decision.take().map(|(_, observation)| observation);
                    self.record_circuit_decision(ctx, *decision_span, outcome, observation)?;
                }
                Op::ObserveDecisionArm(decision_span, kind, arm_index) => {
                    let observation = active_decision.take().map(|(_, observation)| observation);
                    self.record_circuit_decision_arm(
                        ctx,
                        *decision_span,
                        kind,
                        *arm_index as usize,
                        observation,
                    )?;
                }
                Op::BeginLoopDecision(decision_span, kind) => {
                    let observation = self.begin_circuit_decision(ctx, *decision_span)?;
                    loop_decisions.push(VmLoopDecision {
                        span: *decision_span,
                        kind,
                        admitted: 0,
                        observation,
                    });
                }
                Op::CountLoopIteration => {
                    let entry = loop_decisions
                        .last_mut()
                        .expect("loop count op inside its compiled loop");
                    entry.admitted += 1;
                }
                Op::ObserveLoopExit(disposition) => {
                    let entry = loop_decisions
                        .pop()
                        .expect("loop exit op paired with its begin op");
                    self.record_circuit_loop_decision(
                        ctx,
                        entry.span,
                        entry.kind,
                        disposition,
                        entry.admitted,
                        entry.observation,
                    )?;
                }
                Op::GetIter => {
                    let v = stack.pop().unwrap();
                    let items = self.vm_iter(ctx, &v, span)?;
                    stack.push(Value::list(items));
                }
                Op::Len => {
                    let v = stack.pop().unwrap();
                    stack.push(Value::Int(self.vm_len(&v)));
                }
                Op::Return => return Ok(stack.pop().unwrap()),
                Op::ReturnNone => return Ok(Value::None),
            }
        }
        Ok(Value::None)
    }

    /// Dispatch `recv.method(args)`: a module namespace goes straight to the
    /// namespaced builtin (no "ns.method" string), everything else through the
    /// normal bound-method path.
    fn vm_call_method(
        &mut self,
        ctx: &Ctx,
        recv: Value,
        method: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        match &recv {
            Value::Module(ns)
                if ns.as_ref() == "math"
                    && crate::prelude::MATH_CONSTANTS
                        .iter()
                        .any(|(constant, _)| constant == &method) =>
            {
                let callee = self.eval_attr(ctx, &recv, method, span)?;
                return self.call_value(ctx, &callee, args, kwargs, span);
            }
            Value::Module(ns) => {
                return crate::prelude::call_namespaced(self, ctx, ns, method, args, kwargs, span);
            }
            // The tree evaluator resolves a bridge attribute to its exposed
            // function before calling it.  Preserve that route in the VM so the
            // foreign bridge dispatch (and its exact codecs) is not mistaken for
            // an ordinary bound method on the bridge object.
            Value::Bridge(_) => {
                let callee = self.eval_attr(ctx, &recv, method, span)?;
                return self.call_value(ctx, &callee, args, kwargs, span);
            }
            _ => {}
        }
        let b = Rc::new(BoundVal {
            recv,
            method: method.to_string(),
        });
        self.call_bound(ctx, &b, args, kwargs, span)
    }
}

/// Fast arithmetic/comparison for same-type numeric operands — must match
/// `binary_values` exactly (Int stays Int for +−*%; comparisons → Bool). Returns
/// None for anything else (mixed types, Div, non-numeric) so the caller defers
/// to the full dispatch. This keeps VM results bit-identical to the tree-walker.
fn fast_bin(op: BinOp, l: &Value, r: &Value) -> Option<Value> {
    use BinOp::*;
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => match op {
            // Arithmetic: checked i64 ops — identical to binary_values' Int/Int
            // arms. On overflow return None so the caller defers to the full
            // dispatch, which raises OverflowError (keeps VM ≡ tree-walker).
            Add => a.checked_add(*b).map(Value::Int),
            Sub => a.checked_sub(*b).map(Value::Int),
            Mul => a.checked_mul(*b).map(Value::Int),
            Mod if *b != 0 => {
                // Floored modulo — parity with binary_values (§5.40).
                sema_math::python_i64_divmod(*a, *b).map(|(_, remainder)| Value::Int(remainder))
            }
            Lt => Some(Value::Bool(a < b)),
            LtEq => Some(Value::Bool(a <= b)),
            Gt => Some(Value::Bool(a > b)),
            GtEq => Some(Value::Bool(a >= b)),
            _ => None, // Eq/NotEq (eq_val), Div, Pow, Mod-by-zero → full dispatch
        },
        (Value::Float(a), Value::Float(b)) => Some(match op {
            Add => Value::Float(a + b),
            Sub => Value::Float(a - b),
            Mul => Value::Float(a * b),
            Lt => Value::Bool(a < b),
            LtEq => Value::Bool(a <= b),
            Gt => Value::Bool(a > b),
            GtEq => Value::Bool(a >= b),
            _ => return None,
        }),
        _ => None,
    }
}

fn pop_args(stack: &mut Vec<Value>, argc: usize) -> Vec<Value> {
    let at = stack.len() - argc;
    stack.split_off(at)
}

fn pop_args_kw(
    stack: &mut Vec<Value>,
    argc: usize,
    kwnames: &Value,
) -> (Vec<Value>, Vec<(String, Value)>) {
    let names: Vec<String> = match kwnames {
        Value::Tuple(t) => t.iter().map(|v| v.display()).collect(),
        _ => Vec::new(),
    };
    let total = argc + names.len();
    let at = stack.len() - total;
    let mut all = stack.split_off(at);
    let kw_vals = all.split_off(argc);
    let kwargs = names.into_iter().zip(kw_vals).collect();
    (all, kwargs)
}
