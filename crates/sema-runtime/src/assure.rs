//! `sema assure` — the verification engine (LANGUAGE §5.7). "Verification is
//! default-on" is a headline ruling; this makes it real:
//!
//! 1. **Tests** — every `test "name":` block is executed; only normal completion
//!    without a contract violation or runtime error passes.
//! 2. **Properties** — every function with an `ensure` postcondition is *fuzzed*:
//!    inputs are generated from its parameter types and the function is called
//!    many times; a failed `ensure`, runtime error, or escaped control-flow value
//!    is a counterexample (property falsified).
//! 3. **Mutation adequacy** (grade `gold`) — the program is systematically
//!    mutated (operators flipped, literals nudged) and the tests+properties are
//!    re-run against each mutant; a mutant that still passes everything
//!    *survived*, exposing a gap. The adequacy score is killed / total.
//!
//! Grades gate the run: `bronze` = tests pass; `silver` = tests + properties
//! pass; `gold` = that plus a mutation score at/above threshold.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::parser;

use crate::check::{check_project, Severity};
use crate::dict::DictVal;
use crate::interp::Interp;
use crate::value::{FnVal, Value};

const PROPERTY_CASES: usize = 64;
const MAX_PROPERTY_ATTEMPTS: usize = PROPERTY_CASES * 16;
const MAX_GEN_DEPTH: usize = 8;
const MAX_GEN_NODES: usize = 256;
const MAX_GEN_VALUES_PER_CASE: usize = 4_096;
const MAX_GEN_SEQUENCE_LEN: usize = 4_096;
const MAX_STRUCT_ATTEMPTS: usize = 128;
const GOLD_MUTATION_THRESHOLD: f64 = 0.5; // ≥50% mutants killed for gold
const MAX_MUTANTS: usize = 120; // keep a run bounded
const MAX_TARGET_MUTANTS: usize = 32;
const MAX_GOLD_TARGETS: usize = 32;
const DEFAULT_MAX_ASSURANCE_EXECUTIONS: usize = 100_000;
const MAX_ASSURANCE_EXECUTIONS: usize = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Grade {
    Bronze,
    Silver,
    Gold,
}

impl Grade {
    fn parse(value: &str, source: &str) -> Result<Self, String> {
        match value {
            "bronze" => Ok(Self::Bronze),
            "silver" => Ok(Self::Silver),
            "gold" => Ok(Self::Gold),
            _ => Err(format!(
                "invalid assurance grade {value:?} from {source}; expected bronze|silver|gold"
            )),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Bronze => "bronze",
            Self::Silver => "silver",
            Self::Gold => "gold",
        }
    }
}

pub struct AssureReport {
    pub tests: Vec<(String, bool, String)>, // (name, passed, detail)
    pub properties: Vec<(String, usize, Option<String>)>, // (fn, cases, counterexample)
    pub mutation: Option<(usize, usize)>,   // (killed, total)
    pub mutation_eligible: Option<usize>,
    /// Per-`@assure(gold)` callable scores: (name, killed, sampled, eligible).
    pub mutation_targets: Vec<(String, usize, usize, usize)>,
    /// Work that could not produce sufficient verification evidence. Amber is
    /// non-passing, but distinct from a falsified property or killed-score
    /// failure.
    pub inadequacies: Vec<(String, String)>,
    pub budget: AssureBudgetReport,
    /// `green`, `amber`, or `red`.
    pub status: String,
    pub grade: String,
    pub pass: bool,
}

pub struct AssureBudgetReport {
    pub executions_used: usize,
    pub executions_max: usize,
    pub exhausted: bool,
}

struct AssureBudget {
    used: usize,
    max: usize,
    exhausted: bool,
}

impl AssureBudget {
    fn new(max: usize) -> Self {
        Self {
            used: 0,
            max,
            exhausted: false,
        }
    }

    fn take(&mut self) -> Result<(), String> {
        if self.used >= self.max {
            self.exhausted = true;
            return Err(format!(
                "whole-assurance execution budget exhausted after {}/{} test/property executions",
                self.used, self.max
            ));
        }
        self.used += 1;
        Ok(())
    }

    fn report(&self) -> AssureBudgetReport {
        AssureBudgetReport {
            executions_used: self.used,
            executions_max: self.max,
            exhausted: self.exhausted,
        }
    }
}

/// Run the verification engine over a project at the requested grade.
pub fn run_assure(root: &Path, grade: &str) -> Result<AssureReport, String> {
    let diags = check_project(root)?;
    let errors: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    if !errors.is_empty() {
        let details = errors
            .iter()
            .map(|d| format!("{}:{}:{}: {}", d.file, d.line, d.col, d.message))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!("static check failed before assurance:\n{details}"));
    }
    let pkg = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .replace('-', "_");
    let parsed = parse_project(root)?;
    let effective_grade = resolve_grade(root, &parsed, grade)?;
    enforce_cli_grade(&parsed, effective_grade.label())?;
    let gold_scope = GoldScope::resolve(root, &parsed, grade)?;
    let mut budget = AssureBudget::new(assurance_execution_limit(root)?);

    // Baseline: tests + properties on the unmutated program.
    let (tests, properties, mut inadequacies) = run_suite(root, &pkg, &parsed, &mut budget)?;
    if effective_grade >= Grade::Silver && tests.is_empty() && properties.is_empty() {
        inadequacies.push((
            "project assurance coverage".to_string(),
            "Silver/Gold assurance requires at least one executable test or generated property"
                .to_string(),
        ));
    }
    let tests_pass = tests.iter().all(|(_, ok, _)| *ok);
    let props_pass = properties.iter().all(|(_, _, cx)| cx.is_none());

    // Mutation adequacy only runs after a complete, passing baseline. Mutating
    // an already-red or evidence-incomplete suite cannot strengthen its result.
    let mut mutation_targets = Vec::new();
    let (mutation, mutation_eligible) =
        if effective_grade == Grade::Gold && tests_pass && props_pass && inadequacies.is_empty() {
            let (targets, target_inadequacies) =
                run_target_mutation(root, &pkg, &parsed, &gold_scope, &mut budget)?;
            mutation_targets = targets;
            inadequacies.extend(target_inadequacies);
            if inadequacies.is_empty() {
                let (killed, sampled, eligible, mutation_inadequacies) =
                    run_mutation(root, &pkg, &parsed, &mut budget)?;
                inadequacies.extend(mutation_inadequacies);
                if eligible == 0 {
                    inadequacies.push((
                        "mutation adequacy".to_string(),
                        "Gold assurance found no eligible implementation mutation sites"
                            .to_string(),
                    ));
                }
                (Some((killed, sampled)), Some(eligible))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

    let completed_mutation_failure = effective_grade == Grade::Gold
        && (mutation.is_some_and(|(killed, total)| {
            total > 0 && killed as f64 / (total as f64) < GOLD_MUTATION_THRESHOLD
        }) || mutation_targets.iter().any(|(_, killed, sampled, _)| {
            *sampled > 0 && *killed as f64 / (*sampled as f64) < GOLD_MUTATION_THRESHOLD
        }));
    let red = !tests_pass || !props_pass || completed_mutation_failure;
    let status = if red {
        "red"
    } else if !inadequacies.is_empty() {
        "amber"
    } else {
        "green"
    };
    let pass = status == "green";

    Ok(AssureReport {
        tests,
        properties,
        mutation,
        mutation_eligible,
        mutation_targets,
        inadequacies,
        budget: budget.report(),
        status: status.to_string(),
        grade: effective_grade.label().to_string(),
        pass,
    })
}

fn assurance_execution_limit(root: &Path) -> Result<usize, String> {
    let config = crate::config::Config::load(root)?;
    let Some(value) = config.values.get("assurance.max_executions") else {
        return Ok(DEFAULT_MAX_ASSURANCE_EXECUTIONS);
    };
    let parsed = value.parse::<usize>().map_err(|_| {
        format!(
            "invalid sema.toml [assurance] max_executions {value:?}; expected a positive integer"
        )
    })?;
    if parsed == 0 || parsed > MAX_ASSURANCE_EXECUTIONS {
        return Err(format!(
            "sema.toml [assurance] max_executions must be within 1..={MAX_ASSURANCE_EXECUTIONS}"
        ));
    }
    Ok(parsed)
}

fn resolve_grade(
    root: &Path,
    parsed: &[(String, String, Module)],
    requested: &str,
) -> Result<Grade, String> {
    let mut effective = Grade::parse(requested, "CLI")?;
    let config = crate::config::Config::load(root)?;
    if let Some(value) = config.values.get("assurance.default") {
        effective = effective.max(Grade::parse(value, "sema.toml [assurance] default")?);
    }
    for (module_name, _, module) in parsed {
        for decl in &module.decls {
            if let DeclKind::Assure { grade } = &decl.kind {
                effective = effective.max(Grade::parse(
                    grade,
                    &format!("module `{module_name}` assure declaration"),
                )?);
            }
        }
        let mut defs = Vec::new();
        for decl in &module.decls {
            collect_grade_defs(&decl.kind, &mut defs);
        }
        for def in defs {
            if let Some(grade) = function_grade(def)? {
                effective = effective.max(grade);
            }
        }
    }
    Ok(effective)
}

fn function_grade(def: &FnDef) -> Result<Option<Grade>, String> {
    let Some(decorator) = def
        .decorators
        .iter()
        .find(|decorator| decorator.name.as_slice() == ["assure"])
    else {
        return Ok(None);
    };
    let Some(args) = &decorator.args else {
        return Err(format!(
            "@assure on {}() requires exactly one grade",
            def.name
        ));
    };
    if !args.kwargs.is_empty() || args.args.len() != 1 {
        return Err(format!(
            "@assure on {}() requires exactly one grade",
            def.name
        ));
    }
    let value = match &args.args[0].kind {
        ExprKind::Name(value) | ExprKind::Lit(Lit::Str(value)) => value.as_str(),
        _ => {
            return Err(format!(
                "@assure on {}() requires bronze, silver, or gold",
                def.name
            ))
        }
    };
    Grade::parse(value, &format!("@assure on {}()", def.name)).map(Some)
}

fn enforce_cli_grade(parsed: &[(String, String, Module)], grade: &str) -> Result<(), String> {
    if !matches!(grade, "silver" | "gold") {
        return Ok(());
    }
    let mut defs = Vec::new();
    for (_, _, module) in parsed {
        for decl in &module.decls {
            collect_defs(&decl.kind, &mut defs);
            if let DeclKind::Operator(operator) = &decl.kind {
                if !operator.simulate && operator.by.is_none() {
                    enforce_effect_row(
                        &format!("operator {}", operator.op),
                        operator.effects.as_deref(),
                        grade,
                    )?;
                }
            }
        }
    }
    for def in defs {
        if def.sig_only || def.simulate || def.by.is_some() || def.from.is_some() {
            continue;
        }
        enforce_effect_row(&format!("{}()", def.name), def.effects.as_deref(), grade)?;
    }
    Ok(())
}

fn enforce_effect_row(name: &str, effects: Option<&[Effect]>, grade: &str) -> Result<(), String> {
    match effects {
        Some(effects) if row_is_wildcard(effects) => Err(format!(
            "{name} uses !{{*}}, which is not allowed at assure {grade}"
        )),
        None => Err(format!(
            "{name} has no effect row; assure {grade} requires explicit !{{...}}"
        )),
        _ => Ok(()),
    }
}

fn collect_defs<'a>(kind: &'a DeclKind, out: &mut Vec<&'a FnDef>) {
    match kind {
        // `provide` has no effect-row slot in the grammar (§5.15).
        DeclKind::Def(def) => {
            out.push(def);
            collect_block_defs(&def.body, out);
        }
        DeclKind::Agent(agent) => {
            out.push(&agent.callable);
            collect_block_defs(&agent.callable.body, out);
        }
        DeclKind::Circuit(circuit) => {
            out.push(&circuit.callable);
            collect_block_defs(&circuit.callable.body, out);
        }
        DeclKind::Struct(value) => collect_block_defs(&value.items, out),
        DeclKind::Enum(value) => collect_block_defs(&value.items, out),
        DeclKind::Trait(value) | DeclKind::Suite(value) => collect_block_defs(&value.body, out),
        DeclKind::Impl(value) => collect_block_defs(&value.items, out),
        DeclKind::Bridge(value) => collect_block_defs(&value.items, out),
        DeclKind::Provide(def) => collect_block_defs(&def.body, out),
        DeclKind::Operator(operator) => collect_block_defs(&operator.body, out),
        DeclKind::Test { body, .. } => collect_block_defs(body, out),
        DeclKind::Stmt(statement) => collect_block_defs(std::slice::from_ref(statement), out),
        _ => {}
    }
}

fn collect_block_defs<'a>(block: &'a [Stmt], out: &mut Vec<&'a FnDef>) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(def) => {
                out.push(def);
                collect_block_defs(&def.body, out);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    collect_block_defs(body, out);
                }
                if let Some(body) = else_ {
                    collect_block_defs(body, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => collect_block_defs(body, out),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_block_defs(&arm.body, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_block_defs(body, out);
                for arm in excepts {
                    collect_block_defs(&arm.body, out);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_block_defs(body, out),
            _ => {}
        }
    }
}

fn collect_grade_defs<'a>(kind: &'a DeclKind, out: &mut Vec<&'a FnDef>) {
    match kind {
        DeclKind::Def(def) | DeclKind::Provide(def) => {
            out.push(def);
            collect_grade_block(&def.body, out);
        }
        DeclKind::Agent(agent) => {
            out.push(&agent.callable);
            collect_grade_block(&agent.callable.body, out);
        }
        DeclKind::Circuit(circuit) => {
            out.push(&circuit.callable);
            collect_grade_block(&circuit.callable.body, out);
        }
        DeclKind::Struct(value) => collect_grade_block(&value.items, out),
        DeclKind::Enum(value) => collect_grade_block(&value.items, out),
        DeclKind::Trait(value) | DeclKind::Suite(value) => collect_grade_block(&value.body, out),
        DeclKind::Impl(value) => collect_grade_block(&value.items, out),
        DeclKind::Bridge(value) => collect_grade_block(&value.items, out),
        DeclKind::Operator(operator) => collect_grade_block(&operator.body, out),
        DeclKind::Test { body, .. } => collect_grade_block(body, out),
        DeclKind::Stmt(statement) => collect_grade_block(std::slice::from_ref(statement), out),
        _ => {}
    }
}

fn collect_grade_block<'a>(block: &'a [Stmt], out: &mut Vec<&'a FnDef>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => {
                out.push(def);
                collect_grade_block(&def.body, out);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    collect_grade_block(body, out);
                }
                if let Some(body) = else_ {
                    collect_grade_block(body, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => collect_grade_block(body, out),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_grade_block(&arm.body, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_grade_block(body, out);
                for arm in excepts {
                    collect_grade_block(&arm.body, out);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_grade_block(body, out),
            _ => {}
        }
    }
}

fn parse_project(root: &Path) -> Result<Vec<(String, String, Module)>, String> {
    let mut out = Vec::new();
    for (name, path) in crate::loader::discover_project_modules(root, true)? {
        let src = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let module = parser::parse(&src)
            .map_err(|e| format!("{}: parse error: {}", path.display(), e.message))?;
        out.push((name, src, module));
    }
    Ok(out)
}

/// Build an interpreter from the parsed modules and run tests + property fuzzing.
fn run_suite(
    root: &Path,
    pkg: &str,
    parsed: &[(String, String, Module)],
    budget: &mut AssureBudget,
) -> Result<
    (
        Vec<(String, bool, String)>,
        Vec<(String, usize, Option<String>)>,
        Vec<(String, String)>,
    ),
    String,
> {
    let mut interp = Interp::build_from_modules(root, pkg, parsed.to_vec())?;
    interp.suppress_program_output = true;
    let mut inadequacies = Vec::new();
    let mut context_coverage = BTreeSet::new();

    // Tests: execute each `test "name":` block.
    let mut tests = Vec::new();
    for (name, _, module) in parsed {
        for decl in &module.decls {
            if let DeclKind::Test { name: tname, body } = &decl.kind {
                if let Err(detail) = budget.take() {
                    inadequacies.push((format!("test {tname}"), detail));
                    continue;
                }
                let ctx = interp.ctx(name);
                let body = body.clone();
                match interp.exec_block(&ctx, &body) {
                    Ok(()) => tests.push((tname.clone(), true, String::new())),
                    Err(crate::errors::Flow::Error(e)) => tests.push((
                        tname.clone(),
                        false,
                        format!("{}: {}", e.kind(), e.message()),
                    )),
                    Err(flow) => tests.push((
                        tname.clone(),
                        false,
                        format!("unexpected control flow {flow:?}"),
                    )),
                }
            }
        }
    }

    // Properties: fuzz functions that declare an `ensure`.
    let mut properties = Vec::new();
    let mut rng = Rng::new(0x5E4A_A55E ^ (parsed.len() as u64).wrapping_mul(0x9E37_79B9));
    for (name, _, module) in parsed {
        for decl in &module.decls {
            let f = match &decl.kind {
                DeclKind::Def(f) | DeclKind::Provide(f) => f.as_ref(),
                DeclKind::Agent(agent) => &agent.callable,
                DeclKind::Circuit(circuit) => &circuit.callable,
                _ => continue,
            };
            if f.sig_only {
                continue;
            }
            if !has_signature_ensure(&f.body) {
                continue;
            }
            if f.from.is_some() {
                inadequacies.push((
                    f.name.clone(),
                    "ported callable requires current-source differential evidence; assurance does not accept synthesized extern output as a property run"
                        .to_string(),
                ));
                continue;
            }
            let gens = match param_gens(f, name, parsed) {
                Ok(gens) => gens,
                Err(detail) => {
                    inadequacies.push((f.name.clone(), detail));
                    continue;
                }
            };
            let callee = match interp.menv(name).get(&f.name) {
                Some(
                    value @ (Value::Fn(_)
                    | Value::Decorated(_)
                    | Value::Agent(_)
                    | Value::Circuit(_)),
                ) => value,
                _ => {
                    inadequacies.push((
                        f.name.clone(),
                        "assurance could not resolve the function under test".to_string(),
                    ));
                    continue;
                }
            };
            match fuzz_fn(
                &mut interp,
                name,
                f,
                &callee,
                &gens,
                &mut rng,
                budget,
                PROPERTY_CASES,
            ) {
                Ok((cases, counterexample)) => {
                    record_context_coverage(&f.body, cases, &counterexample, &mut context_coverage);
                    properties.push((f.name.clone(), cases, counterexample))
                }
                Err(detail) => inadequacies.push((f.name.clone(), detail)),
            }
        }
        run_method_properties(
            &mut interp,
            name,
            module,
            parsed,
            &mut rng,
            budget,
            &mut properties,
            &mut inadequacies,
            &mut context_coverage,
        );
        run_special_properties(
            &mut interp,
            name,
            module,
            parsed,
            &mut rng,
            budget,
            &mut properties,
            &mut inadequacies,
            &mut context_coverage,
        );
    }
    for (_, _, module) in parsed {
        collect_inadequate_contract_surfaces(module, &context_coverage, &mut inadequacies);
    }

    Ok((tests, properties, inadequacies))
}

fn property_callee(value: Value) -> Value {
    value
}

fn record_context_coverage(
    body: &Block,
    cases: usize,
    counterexample: &Option<String>,
    coverage: &mut BTreeSet<(String, String)>,
) {
    if cases != PROPERTY_CASES || counterexample.is_some() {
        return;
    }
    for statement in callable_signature_preamble(body) {
        let StmtKind::Directive { name, args, .. } = &statement.kind else {
            continue;
        };
        if name != "use"
            || !matches!(args.first().map(|arg| &arg.kind), Some(ExprKind::Name(kind)) if kind == "context")
        {
            continue;
        }
        let Some(Expr {
            kind: ExprKind::Call { func, .. },
            ..
        }) = args.get(1)
        else {
            continue;
        };
        let ExprKind::Attr {
            obj,
            name: transition,
        } = &func.kind
        else {
            continue;
        };
        let ExprKind::Name(context) = &obj.kind else {
            continue;
        };
        coverage.insert((context.clone(), transition.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
fn run_special_properties(
    interp: &mut Interp,
    module_name: &str,
    module: &Module,
    parsed: &[(String, String, Module)],
    rng: &mut Rng,
    budget: &mut AssureBudget,
    properties: &mut Vec<(String, usize, Option<String>)>,
    inadequacies: &mut Vec<(String, String)>,
    context_coverage: &mut BTreeSet<(String, String)>,
) {
    let operator_indices: Vec<usize> = interp
        .operators
        .iter()
        .enumerate()
        .filter_map(|(index, info)| (info.module == module_name).then_some(index))
        .collect();
    let mut operator_position = 0;
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Operator(operator) => {
                let index = operator_indices.get(operator_position).copied();
                operator_position += 1;
                if !has_signature_ensure(&operator.body) {
                    continue;
                }
                let name = format!("operator {}", operator.op);
                let Some(index) = index else {
                    inadequacies.push((name, "assurance could not resolve the operator".into()));
                    continue;
                };
                let def = operator_fn(decl.span, operator);
                let gens = match param_gens(&def, module_name, parsed) {
                    Ok(gens) if gens.len() == 2 => gens,
                    Ok(_) => {
                        inadequacies
                            .push((name, "assurance currently requires binary operators".into()));
                        continue;
                    }
                    Err(detail) => {
                        inadequacies.push((name, detail));
                        continue;
                    }
                };
                match fuzz_operator(interp, module_name, index, &def, &gens, rng, budget) {
                    Ok((cases, counterexample)) => {
                        record_context_coverage(
                            &def.body,
                            cases,
                            &counterexample,
                            context_coverage,
                        );
                        properties.push((name, cases, counterexample));
                    }
                    Err(detail) => inadequacies.push((name, detail)),
                }
            }
            DeclKind::Bridge(bridge) => {
                let live_mode = crate::interop::live_bridge_family(&bridge.mode).is_some();
                let mut defs = Vec::new();
                collect_bridge_defs(&bridge.items, &mut defs);
                for def in defs {
                    if def.sig_only || !has_signature_ensure(&def.body) {
                        continue;
                    }
                    let name = format!("{}.{}", bridge.name, def.name);
                    if !live_mode {
                        inadequacies.push((
                            name,
                            format!(
                                "bridge mode {:?} has no live assurance backend",
                                bridge.mode
                            ),
                        ));
                        continue;
                    }
                    let gens = match param_gens(def, module_name, parsed) {
                        Ok(gens) => gens,
                        Err(detail) => {
                            inadequacies.push((name, detail));
                            continue;
                        }
                    };
                    let callee = Value::Fn(Rc::new(FnVal {
                        def: Rc::new(def.clone()),
                        module: module_name.to_string(),
                        captured: None,
                    }));
                    let previous_strict = interp.strict;
                    interp.strict = true;
                    let target_cases = if gens.is_empty() { 1 } else { PROPERTY_CASES };
                    let outcome = fuzz_fn(
                        interp,
                        module_name,
                        def,
                        &callee,
                        &gens,
                        rng,
                        budget,
                        target_cases,
                    );
                    interp.strict = previous_strict;
                    match outcome {
                        Ok((cases, counterexample)) => {
                            record_context_coverage(
                                &def.body,
                                cases,
                                &counterexample,
                                context_coverage,
                            );
                            properties.push((name, cases, counterexample))
                        }
                        Err(detail) => inadequacies.push((name, detail)),
                    }
                }
            }
            DeclKind::Suite(suite) if suite.kw == "template" && has_ensure(&suite.body) => {
                let name = format!("template {}", suite.name);
                let Some(head) = suite
                    .body
                    .iter()
                    .find_map(|statement| match &statement.kind {
                        StmtKind::Def(def) if def.name == "__head" => Some(def.as_ref()),
                        _ => None,
                    })
                else {
                    inadequacies.push((name, "template signature is unavailable".into()));
                    continue;
                };
                let gens = match param_gens(head, module_name, parsed) {
                    Ok(gens) => gens,
                    Err(detail) => {
                        inadequacies.push((name, detail));
                        continue;
                    }
                };
                let Some(callee @ Value::Suite(_)) = interp.menv(module_name).get(&suite.name)
                else {
                    inadequacies.push((name, "assurance could not resolve the template".into()));
                    continue;
                };
                let mut def = head.clone();
                def.name = suite.name.clone();
                def.body = suite.body.clone();
                match fuzz_fn(
                    interp,
                    module_name,
                    &def,
                    &callee,
                    &gens,
                    rng,
                    budget,
                    PROPERTY_CASES,
                ) {
                    Ok((cases, counterexample)) => {
                        record_context_coverage(
                            &def.body,
                            cases,
                            &counterexample,
                            context_coverage,
                        );
                        properties.push((name, cases, counterexample));
                    }
                    Err(detail) => inadequacies.push((name, detail)),
                }
            }
            DeclKind::Suite(suite) if suite.kw == "policy" => {
                for statement in &suite.body {
                    let StmtKind::Def(def) = &statement.kind else {
                        continue;
                    };
                    if def.sig_only || !has_signature_ensure(&def.body) {
                        continue;
                    }
                    let name = def.name.clone();
                    let gens = match param_gens(def, module_name, parsed) {
                        Ok(gens) => gens,
                        Err(detail) => {
                            inadequacies.push((name, detail));
                            continue;
                        }
                    };
                    let Some(callee) = interp.menv(module_name).get(&def.name) else {
                        inadequacies
                            .push((name, "assurance could not resolve policy helper".into()));
                        continue;
                    };
                    let callee = property_callee(callee);
                    match fuzz_fn(
                        interp,
                        module_name,
                        def,
                        &callee,
                        &gens,
                        rng,
                        budget,
                        PROPERTY_CASES,
                    ) {
                        Ok((cases, counterexample)) => {
                            record_context_coverage(
                                &def.body,
                                cases,
                                &counterexample,
                                context_coverage,
                            );
                            properties.push((name, cases, counterexample))
                        }
                        Err(detail) => inadequacies.push((name, detail)),
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_inadequate_contract_surfaces(
    module: &Module,
    context_coverage: &BTreeSet<(String, String)>,
    inadequacies: &mut Vec<(String, String)>,
) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def) => {
                collect_nested_contracts(&def.body, &def.name, inadequacies)
            }
            DeclKind::Agent(agent) => {
                collect_nested_contracts(&agent.callable.body, &agent.callable.name, inadequacies)
            }
            DeclKind::Circuit(circuit) => collect_nested_contracts(
                &circuit.callable.body,
                &circuit.callable.name,
                inadequacies,
            ),
            DeclKind::Struct(owner) => {
                collect_method_nested_contracts(&owner.items, &owner.name, inadequacies)
            }
            DeclKind::Enum(owner) => {
                collect_method_nested_contracts(&owner.items, &owner.name, inadequacies)
            }
            DeclKind::Impl(value) => collect_method_nested_contracts(
                &value.items,
                &type_display_name(&value.for_type),
                inadequacies,
            ),
            DeclKind::Bridge(bridge) => {
                let mut defs = Vec::new();
                collect_bridge_defs(&bridge.items, &mut defs);
                for def in defs {
                    collect_nested_contracts(
                        &def.body,
                        &format!("{}.{}", bridge.name, def.name),
                        inadequacies,
                    );
                }
            }
            DeclKind::Operator(operator) => collect_nested_contracts(
                &operator.body,
                &format!("operator {}", operator.op),
                inadequacies,
            ),
            DeclKind::Test { name, body } => {
                collect_nested_contracts(body, &format!("test {name}"), inadequacies)
            }
            DeclKind::Stmt(statement) => collect_nested_contracts(
                std::slice::from_ref(statement),
                "module statement",
                inadequacies,
            ),
            DeclKind::Trait(trait_decl) => {
                for statement in &trait_decl.body {
                    match &statement.kind {
                        StmtKind::Def(def) if has_signature_ensure(&def.body) => {
                            inadequacies.push((
                                format!("trait {}.{}", trait_decl.name, def.name),
                                "trait-law property instantiation is not yet implemented".into(),
                            ))
                        }
                        StmtKind::Directive { name, .. } if name == "law" => inadequacies.push((
                            format!("trait {} law", trait_decl.name),
                            "trait-law property instantiation is not yet implemented".into(),
                        )),
                        _ => {}
                    }
                }
            }
            DeclKind::Suite(suite) if suite.kw == "context" => {
                collect_inadequate_context_contracts(suite, context_coverage, inadequacies);
            }
            DeclKind::Suite(suite)
                if suite.kw != "template"
                    && suite.kw != "policy"
                    && suite.kw != "context"
                    && has_ensure(&suite.body) =>
            {
                inadequacies.push((
                    format!("{} {}", suite.kw, suite.name),
                    "assurance cannot yet instantiate this contract-bearing suite".into(),
                ));
            }
            DeclKind::Suite(suite)
                if suite.kw != "template" && suite.kw != "policy" && suite.kw != "context" =>
            {
                for statement in &suite.body {
                    if let StmtKind::Def(def) = &statement.kind {
                        if !def.sig_only && has_signature_ensure(&def.body) {
                            inadequacies.push((
                                format!("{} {}.{}", suite.kw, suite.name, def.name),
                                "assurance cannot yet instantiate this contract-bearing suite method"
                                    .into(),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_inadequate_context_contracts(
    suite: &SuiteDecl,
    coverage: &BTreeSet<(String, String)>,
    inadequacies: &mut Vec<(String, String)>,
) {
    let transitions = suite
        .body
        .iter()
        .filter_map(|statement| {
            let StmtKind::Directive {
                name,
                args,
                kwargs,
                body,
            } = &statement.kind
            else {
                return None;
            };
            (name == "transition").then(|| {
                let event = kwargs
                    .iter()
                    .find(|(key, _)| key == "on")
                    .and_then(|(_, value)| expr_name(value))
                    .map(str::to_string);
                let source = args
                    .first()
                    .and_then(expr_name)
                    .unwrap_or("<unknown>")
                    .to_string();
                let target = kwargs
                    .iter()
                    .find(|(key, _)| key == "->")
                    .and_then(|(_, value)| expr_name(value))
                    .unwrap_or("<unknown>")
                    .to_string();
                (event, source, target, body.as_ref())
            })
        })
        .collect::<Vec<_>>();

    for (event, source, target, body) in &transitions {
        let Some(body) = body else {
            continue;
        };
        if !has_ensure(body) {
            continue;
        }
        let Some(event) = event else {
            inadequacies.push((
                format!("context {} transition {source} -> {target}", suite.name),
                "contract-bearing context transition has no dispatch event".into(),
            ));
            continue;
        };
        let matching = transitions
            .iter()
            .filter(|(candidate, _, _, _)| candidate.as_ref() == Some(event))
            .count();
        let subject = format!("context {}.{event} ({source} -> {target})", suite.name);
        if matching != 1 {
            inadequacies.push((
                subject,
                format!(
                    "{matching} transitions share this event; a property reference only executes the first runtime match, so duplicate transition contracts are ambiguous or unreachable"
                ),
            ));
        } else if !coverage.contains(&(suite.name.clone(), event.clone())) {
            inadequacies.push((
                subject,
                "contract-bearing context transition is not referenced by any complete property fuzz run"
                    .into(),
            ));
        }
    }

    for statement in &suite.body {
        if matches!(
            &statement.kind,
            StmtKind::Directive { name, .. } if name == "transition"
        ) || !stmt_has_ensure(statement)
        {
            continue;
        }
        inadequacies.push((
            format!("context {} declaration", suite.name),
            "context contract outside a transition has no property-instantiation surface".into(),
        ));
    }
}

fn expr_name(expression: &Expr) -> Option<&str> {
    match &expression.kind {
        ExprKind::Name(name) => Some(name),
        _ => None,
    }
}

fn collect_method_nested_contracts(
    block: &Block,
    owner: &str,
    inadequacies: &mut Vec<(String, String)>,
) {
    for statement in block {
        if let StmtKind::Def(def) = &statement.kind {
            collect_nested_contracts(&def.body, &format!("{owner}.{}", def.name), inadequacies);
        }
    }
}

fn collect_nested_contracts(block: &[Stmt], owner: &str, inadequacies: &mut Vec<(String, String)>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => {
                if has_signature_ensure(&def.body) {
                    inadequacies.push((
                        format!("{owner}.{}", def.name),
                        "nested-function property generation requires its lexical capture environment"
                            .into(),
                    ));
                }
                collect_nested_contracts(&def.body, &format!("{owner}.{}", def.name), inadequacies);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    collect_nested_contracts(body, owner, inadequacies);
                }
                if let Some(body) = else_ {
                    collect_nested_contracts(body, owner, inadequacies);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => collect_nested_contracts(body, owner, inadequacies),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_nested_contracts(&arm.body, owner, inadequacies);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_nested_contracts(body, owner, inadequacies);
                for arm in excepts {
                    collect_nested_contracts(&arm.body, owner, inadequacies);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_nested_contracts(body, owner, inadequacies),
            _ => {}
        }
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

fn collect_bridge_defs<'a>(block: &'a Block, defs: &mut Vec<&'a FnDef>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => defs.push(def),
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_bridge_defs(body, defs),
            _ => {}
        }
    }
}

fn fuzz_operator(
    interp: &mut Interp,
    module: &str,
    index: usize,
    def: &FnDef,
    gens: &[Gen],
    rng: &mut Rng,
    budget: &mut AssureBudget,
) -> Result<(usize, Option<String>), String> {
    let mut cases = 0;
    let ctx = interp.ctx(module);
    for _ in 0..MAX_PROPERTY_ATTEMPTS {
        let mut gen_budget = GenBudget::new();
        let mut args = Vec::with_capacity(2);
        for gen in gens {
            args.push(gen.gen(interp, &ctx, rng, &mut gen_budget)?);
        }
        let arg_show: Vec<String> = args.iter().map(Value::display).collect();
        budget.take()?;
        match interp.call_operator(index, args[0].clone(), args[1].clone()) {
            Ok(_) => {
                cases += 1;
                if cases == PROPERTY_CASES {
                    return Ok((cases, None));
                }
            }
            Err(crate::errors::Flow::Error(error))
                if direct_precondition_rejection(&error, &def.name) => {}
            Err(crate::errors::Flow::Error(error)) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "{}: {} on inputs ({})",
                        error.kind(),
                        error.message(),
                        arg_show.join(", ")
                    )),
                ));
            }
            Err(flow) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "unexpected control flow {flow:?} on inputs ({})",
                        arg_show.join(", ")
                    )),
                ));
            }
        }
    }
    Err(format!(
        "assurance generated only {cases}/{PROPERTY_CASES} inputs satisfying the operator preconditions after {MAX_PROPERTY_ATTEMPTS} bounded attempts"
    ))
}

fn run_method_properties(
    interp: &mut Interp,
    module_name: &str,
    module: &Module,
    parsed: &[(String, String, Module)],
    rng: &mut Rng,
    budget: &mut AssureBudget,
    properties: &mut Vec<(String, usize, Option<String>)>,
    inadequacies: &mut Vec<(String, String)>,
    context_coverage: &mut BTreeSet<(String, String)>,
) {
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Struct(owner) => run_method_block(
                interp,
                module_name,
                &owner.name,
                Type {
                    span: decl.span,
                    kind: TypeKind::Named {
                        path: vec![owner.name.clone()],
                        args: Vec::new(),
                    },
                },
                &owner.items,
                parsed,
                rng,
                budget,
                properties,
                inadequacies,
                context_coverage,
            ),
            DeclKind::Enum(owner) => run_method_block(
                interp,
                module_name,
                &owner.name,
                Type {
                    span: decl.span,
                    kind: TypeKind::Named {
                        path: vec![owner.name.clone()],
                        args: Vec::new(),
                    },
                },
                &owner.items,
                parsed,
                rng,
                budget,
                properties,
                inadequacies,
                context_coverage,
            ),
            DeclKind::Impl(value) => {
                let owner = type_display_name(&value.for_type);
                run_method_block(
                    interp,
                    module_name,
                    &owner,
                    value.for_type.clone(),
                    &value.items,
                    parsed,
                    rng,
                    budget,
                    properties,
                    inadequacies,
                    context_coverage,
                );
            }
            _ => {}
        }
    }
}

fn type_display_name(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Named { path, .. } => path.join("."),
        _ => "<anonymous>".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_method_block(
    interp: &mut Interp,
    module: &str,
    owner: &str,
    owner_type: Type,
    block: &Block,
    parsed: &[(String, String, Module)],
    rng: &mut Rng,
    budget: &mut AssureBudget,
    properties: &mut Vec<(String, usize, Option<String>)>,
    inadequacies: &mut Vec<(String, String)>,
    context_coverage: &mut BTreeSet<(String, String)>,
) {
    for statement in block {
        let StmtKind::Def(def) = &statement.kind else {
            continue;
        };
        if def.sig_only || !has_signature_ensure(&def.body) {
            continue;
        }
        let property_name = format!("{owner}.{}", def.name);
        if def.from.is_some() {
            inadequacies.push((
                property_name,
                "ported method requires current-source differential evidence; assurance does not accept synthesized extern output as a property run"
                    .to_string(),
            ));
            continue;
        }
        let gens = match method_gens(&owner_type, def, module, parsed) {
            Ok(gens) => gens,
            Err(detail) => {
                inadequacies.push((property_name, detail));
                continue;
            }
        };
        match fuzz_method(interp, module, def, &gens, rng, budget) {
            Ok((cases, counterexample)) => {
                record_context_coverage(&def.body, cases, &counterexample, context_coverage);
                properties.push((property_name, cases, counterexample));
            }
            Err(detail) => inadequacies.push((property_name, detail)),
        }
    }
}

fn method_gens(
    owner: &Type,
    def: &FnDef,
    module: &str,
    parsed: &[(String, String, Module)],
) -> Result<Vec<Gen>, String> {
    let mut stack = Vec::new();
    let mut nodes = 0;
    let receiver = gen_for_type(owner, module, parsed, &mut stack, &mut nodes, 0)
        .map_err(|detail| format!("assurance cannot generate method receiver: {detail}"))?;
    let skip = usize::from(
        def.params
            .first()
            .is_some_and(|parameter| parameter.name == "self"),
    );
    let mut gens = vec![receiver];
    gens.extend(param_gens_from(def, module, parsed, skip)?);
    Ok(gens)
}

fn fuzz_method(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    gens: &[Gen],
    rng: &mut Rng,
    budget: &mut AssureBudget,
) -> Result<(usize, Option<String>), String> {
    let ctx = interp.ctx(module);
    let mut cases = 0;
    for _ in 0..MAX_PROPERTY_ATTEMPTS {
        let mut gen_budget = GenBudget::new();
        let mut generated = Vec::with_capacity(gens.len());
        for gen in gens {
            match gen.gen(interp, &ctx, rng, &mut gen_budget) {
                Ok(value) => generated.push(value),
                Err(detail) => return Err(detail),
            }
        }
        let receiver = generated.remove(0);
        let args = generated;
        let arg_show = std::iter::once(&receiver)
            .chain(args.iter())
            .map(Value::display)
            .collect::<Vec<_>>();
        if !def.decorators.is_empty() {
            match decorated_method_preconditions_hold(interp, module, def, &receiver, &args) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(crate::errors::Flow::Error(error)) => {
                    return Ok((
                        cases + 1,
                        Some(format!(
                            "{}: {} on inputs ({})",
                            error.kind(),
                            error.message(),
                            arg_show.join(", ")
                        )),
                    ));
                }
                Err(flow) => {
                    return Ok((
                        cases + 1,
                        Some(format!(
                            "unexpected control flow {flow:?} on inputs ({})",
                            arg_show.join(", ")
                        )),
                    ));
                }
            }
        }
        budget.take()?;
        match interp.call_instance(
            receiver.clone(),
            Rc::new(def.clone()),
            module.to_string(),
            args.clone(),
            Vec::new(),
        ) {
            Ok(_) => {
                cases += 1;
                if cases == PROPERTY_CASES {
                    return Ok((cases, None));
                }
            }
            Err(crate::errors::Flow::Error(error))
                if direct_precondition_rejection(&error, &def.name) => {}
            Err(crate::errors::Flow::Error(error)) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "{}: {} on inputs ({})",
                        error.kind(),
                        error.message(),
                        arg_show.join(", ")
                    )),
                ));
            }
            Err(flow) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "unexpected control flow {flow:?} on inputs ({})",
                        arg_show.join(", ")
                    )),
                ));
            }
        }
    }
    Err(format!(
        "assurance generated only {cases}/{PROPERTY_CASES} inputs satisfying the method preconditions after {MAX_PROPERTY_ATTEMPTS} bounded attempts"
    ))
}

fn fuzz_fn(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    callee: &Value,
    gens: &[Gen],
    rng: &mut Rng,
    budget: &mut AssureBudget,
    target_cases: usize,
) -> Result<(usize, Option<String>), String> {
    let ctx = interp.ctx(module);
    let mut cases = 0;
    let decorated = matches!(callee, Value::Decorated(_));
    for _ in 0..MAX_PROPERTY_ATTEMPTS {
        let mut gen_budget = GenBudget::new();
        let mut args = Vec::with_capacity(gens.len());
        for gen in gens {
            match gen.gen(interp, &ctx, rng, &mut gen_budget) {
                Ok(value) => args.push(value),
                Err(detail) => return Err(detail),
            }
        }
        shape_direct_membership_preconditions(
            def,
            gens,
            &mut args,
            interp,
            &ctx,
            rng,
            &mut gen_budget,
        )?;
        let arg_show: Vec<String> = args.iter().map(|a| a.display()).collect();
        if decorated {
            match decorated_preconditions_hold(interp, module, def, &args) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(crate::errors::Flow::Error(error)) => {
                    return Ok((
                        cases + 1,
                        Some(format!(
                            "{}: {} on inputs ({})",
                            error.kind(),
                            error.message(),
                            arg_show.join(", ")
                        )),
                    ));
                }
                Err(flow) => {
                    return Ok((
                        cases + 1,
                        Some(format!(
                            "unexpected control flow {flow:?} on inputs ({})",
                            arg_show.join(", ")
                        )),
                    ));
                }
            }
        }
        budget.take()?;
        match interp.call_value(&ctx, callee, args, Vec::new(), def.span) {
            Ok(_) => {
                cases += 1;
                if cases == target_cases {
                    return Ok((cases, None));
                }
            }
            Err(crate::errors::Flow::Error(e)) if direct_precondition_rejection(&e, &def.name) => {}
            Err(crate::errors::Flow::Error(e))
                if e.kind() == "BridgeError" && e.message().contains("(SEMA_STRICT)") =>
            {
                return Err(format!(
                    "live foreign bridge unavailable during assurance: {}",
                    e.message()
                ));
            }
            Err(crate::errors::Flow::Error(e)) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "{}: {} on inputs ({})",
                        e.kind(),
                        e.message(),
                        arg_show.join(", ")
                    )),
                ));
            }
            Err(flow) => {
                return Ok((
                    cases + 1,
                    Some(format!(
                        "unexpected control flow {flow:?} on inputs ({})",
                        arg_show.join(", ")
                    )),
                ))
            }
        }
    }
    Err(format!(
        "assurance generated only {cases}/{target_cases} inputs satisfying the function preconditions after {MAX_PROPERTY_ATTEMPTS} bounded attempts"
    ))
}

fn shape_direct_membership_preconditions(
    def: &FnDef,
    gens: &[Gen],
    args: &mut [Value],
    interp: &mut Interp,
    ctx: &crate::interp::Ctx,
    rng: &mut Rng,
    budget: &mut GenBudget,
) -> Result<(), String> {
    let mut required = vec![Vec::<Value>::new(); args.len()];
    for statement in callable_signature_preamble(&def.body) {
        let StmtKind::Require(expr) = &statement.kind else {
            continue;
        };
        let ExprKind::Binary {
            op: BinOp::In,
            left,
            right,
        } = &expr.kind
        else {
            continue;
        };
        let (ExprKind::Name(member), ExprKind::Name(collection)) = (&left.kind, &right.kind) else {
            continue;
        };
        let Some(member_index) = def
            .params
            .iter()
            .position(|parameter| parameter.name == *member)
        else {
            continue;
        };
        let Some(collection_index) = def
            .params
            .iter()
            .position(|parameter| parameter.name == *collection)
        else {
            continue;
        };
        if member_index == collection_index {
            continue;
        }
        let Some(member) = args.get(member_index).cloned() else {
            continue;
        };
        let protected = &mut required[collection_index];
        if !protected.iter().any(|value| value.eq_val(&member)) {
            protected.push(member.clone());
        }
        match (gens.get(collection_index), args.get(collection_index)) {
            (Some(Gen::Dict { value, max_len, .. }), Some(Value::Dict(entries))) => {
                let contains = entries
                    .try_borrow()
                    .map_err(|_| "assurance dictionary input is already borrowed".to_string())?
                    .contains_value(&member)
                    .map_err(|error| {
                        format!("assurance membership key generation failed: {error}")
                    })?;
                if !contains {
                    let generated = value.gen(interp, ctx, rng, budget)?;
                    let mut entries = entries.try_borrow_mut().map_err(|_| {
                        "assurance dictionary input is already borrowed".to_string()
                    })?;
                    if max_len.is_some_and(|max_len| entries.len() >= max_len) {
                        let Some(evicted) = entries
                            .keys()
                            .find(|key| !protected.iter().any(|required| key.eq_val(required)))
                            .cloned()
                        else {
                            continue;
                        };
                        entries.remove_value(&evicted).map_err(|error| {
                            format!("assurance membership key replacement failed: {error}")
                        })?;
                    }
                    entries.try_insert(member, generated).map_err(|error| {
                        format!("assurance membership key generation failed: {error}")
                    })?;
                }
            }
            (Some(Gen::List { max_len, .. }), Some(Value::List(items))) => {
                let mut items = items
                    .try_borrow_mut()
                    .map_err(|_| "assurance list input is already borrowed".to_string())?;
                if items.iter().any(|item| item.eq_val(&member)) {
                    continue;
                }
                let max_len = max_len.unwrap_or(MAX_GEN_SEQUENCE_LEN);
                if items.len() >= max_len {
                    let Some(replace) = items
                        .iter()
                        .position(|item| !protected.iter().any(|required| item.eq_val(required)))
                    else {
                        continue;
                    };
                    items[replace] = member;
                } else {
                    items.push(member);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn decorated_preconditions_hold(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    args: &[Value],
) -> crate::errors::ExecResult<bool> {
    let ctx = interp.ctx(module);
    interp.bind_params(&ctx, &def.params, args.to_vec(), Vec::new(), &def.name)?;
    interp.contract_depth += 1;
    let result = (|| {
        for statement in callable_signature_preamble(&def.body) {
            if let StmtKind::Require(expr) = &statement.kind {
                if !interp.eval_truth(&ctx, expr)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    })();
    interp.contract_depth -= 1;
    result
}

fn decorated_method_preconditions_hold(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    receiver: &Value,
    args: &[Value],
) -> crate::errors::ExecResult<bool> {
    let ctx = method_contract_context(interp, module, def, receiver, args)?;
    interp.contract_depth += 1;
    let result = (|| {
        for statement in callable_signature_preamble(&def.body) {
            if let StmtKind::Require(expr) = &statement.kind {
                if !interp.eval_truth(&ctx, expr)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    })();
    interp.contract_depth -= 1;
    result
}

fn method_contract_context(
    interp: &mut Interp,
    module: &str,
    def: &FnDef,
    receiver: &Value,
    args: &[Value],
) -> crate::errors::ExecResult<crate::interp::Ctx> {
    let ctx = crate::interp::Ctx {
        module: module.to_string(),
        env: interp.menv(module).child(),
    };
    if let Value::Struct(value) = receiver {
        for (name, value) in value.fields.borrow().iter() {
            ctx.env.declare(name, value.clone());
        }
    }
    ctx.env.declare("self", receiver.clone());
    let mut bound = args.to_vec();
    if def
        .params
        .first()
        .is_some_and(|parameter| parameter.name == "self")
    {
        bound.insert(0, receiver.clone());
    }
    interp.bind_params(&ctx, &def.params, bound, Vec::new(), &def.name)?;
    Ok(ctx)
}

fn direct_precondition_rejection(error: &crate::errors::RtError, function_name: &str) -> bool {
    let direct_names = [
        function_name.to_string(),
        format!("simulate {function_name}"),
    ];
    let direct_message = error.message().starts_with("require failed")
        || error
            .message()
            .starts_with(&format!("simulate {function_name}() require failed"));
    error.kind() == "ContractViolation"
        && direct_message
        && error.trace.len() == 1
        && direct_names.iter().any(|name| name == &error.trace[0])
}

struct GoldScope {
    all: bool,
    modules: BTreeSet<String>,
}

impl GoldScope {
    fn resolve(
        root: &Path,
        parsed: &[(String, String, Module)],
        requested: &str,
    ) -> Result<Self, String> {
        let config = crate::config::Config::load(root)?;
        let manifest_gold = config
            .values
            .get("assurance.default")
            .is_some_and(|grade| grade == "gold");
        let all = Grade::parse(requested, "CLI")? == Grade::Gold || manifest_gold;
        let modules =
            parsed
                .iter()
                .filter_map(|(module_name, _, module)| {
                    module.decls.iter().any(|decl| {
                    matches!(&decl.kind, DeclKind::Assure { grade } if grade == "gold")
                }).then(|| module_name.clone())
                })
                .collect();
        Ok(Self { all, modules })
    }

    fn includes(&self, module: &str) -> bool {
        self.all || self.modules.contains(module)
    }
}

struct GoldTarget {
    module: String,
    label: String,
    span: sema_core::span::Span,
    eligible: usize,
}

fn gold_targets(parsed: &[(String, String, Module)], scope: &GoldScope) -> Vec<GoldTarget> {
    let mut targets = Vec::new();
    for (module_name, _, module) in parsed {
        for decl in &module.decls {
            collect_gold_targets_decl(
                module_name,
                decl.span,
                &decl.kind,
                scope.includes(module_name),
                &mut targets,
            );
        }
    }
    targets
}

fn collect_gold_targets_decl(
    module: &str,
    decl_span: sema_core::span::Span,
    kind: &DeclKind,
    inherited: bool,
    targets: &mut Vec<GoldTarget>,
) {
    match kind {
        DeclKind::Def(def) | DeclKind::Provide(def) => {
            collect_gold_target_fn(module, def, inherited, targets)
        }
        DeclKind::Agent(agent) => {
            collect_gold_target_fn(module, &agent.callable, inherited, targets)
        }
        DeclKind::Circuit(circuit) => {
            collect_gold_target_fn(module, &circuit.callable, inherited, targets)
        }
        DeclKind::Struct(value) => {
            collect_gold_targets_block(module, &value.items, inherited, targets)
        }
        DeclKind::Enum(value) => {
            collect_gold_targets_block(module, &value.items, inherited, targets)
        }
        DeclKind::Trait(value) | DeclKind::Suite(value) => {
            collect_gold_targets_block(module, &value.body, inherited, targets)
        }
        DeclKind::Impl(value) => {
            collect_gold_targets_block(module, &value.items, inherited, targets)
        }
        DeclKind::Bridge(value) => {
            collect_gold_targets_block(module, &value.items, inherited, targets)
        }
        DeclKind::Operator(operator) => {
            let mut eligible = 0;
            count_operator(operator, &mut eligible);
            if inherited && eligible > 0 {
                targets.push(GoldTarget {
                    module: module.to_string(),
                    label: format!("{}.operator {}@{}", module, operator.op, decl_span.start),
                    span: decl_span,
                    eligible,
                });
            }
            collect_gold_targets_block(module, &operator.body, inherited, targets);
        }
        DeclKind::Test { body, .. } => collect_gold_targets_block(module, body, inherited, targets),
        DeclKind::Stmt(statement) => {
            collect_gold_targets_block(module, std::slice::from_ref(statement), inherited, targets)
        }
        _ => {}
    }
}

fn collect_gold_target_fn(
    module: &str,
    def: &FnDef,
    inherited: bool,
    targets: &mut Vec<GoldTarget>,
) {
    let explicit = matches!(function_grade(def), Ok(Some(Grade::Gold)));
    let mut eligible = 0;
    count_fn(def, &mut eligible);
    if explicit || inherited && eligible > 0 {
        targets.push(GoldTarget {
            module: module.to_string(),
            label: format!("{}.{}@{}", module, def.name, def.span.start),
            span: def.span,
            eligible,
        });
    }
    collect_gold_targets_block(module, &def.body, inherited, targets);
}

fn collect_gold_targets_block(
    module: &str,
    block: &[Stmt],
    inherited: bool,
    targets: &mut Vec<GoldTarget>,
) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => collect_gold_target_fn(module, def, inherited, targets),
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    collect_gold_targets_block(module, body, inherited, targets);
                }
                if let Some(body) = else_ {
                    collect_gold_targets_block(module, body, inherited, targets);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => {
                collect_gold_targets_block(module, body, inherited, targets)
            }
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_gold_targets_block(module, &arm.body, inherited, targets);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                collect_gold_targets_block(module, body, inherited, targets);
                for arm in excepts {
                    collect_gold_targets_block(module, &arm.body, inherited, targets);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_gold_targets_block(module, body, inherited, targets),
            _ => {}
        }
    }
}

fn run_target_mutation(
    root: &Path,
    pkg: &str,
    parsed: &[(String, String, Module)],
    scope: &GoldScope,
    budget: &mut AssureBudget,
) -> Result<(Vec<(String, usize, usize, usize)>, Vec<(String, String)>), String> {
    let targets = gold_targets(parsed, scope);
    let mut reports = Vec::new();
    let mut inadequacies = Vec::new();
    if targets.len() > MAX_GOLD_TARGETS {
        inadequacies.push((
            "per-function mutation".into(),
            format!(
                "{} Gold callables exceed the {MAX_GOLD_TARGETS}-target assurance limit",
                targets.len()
            ),
        ));
    }
    for target in targets.iter().take(MAX_GOLD_TARGETS) {
        if target.eligible == 0 {
            reports.push((target.label.clone(), 0, 0, 0));
            inadequacies.push((
                target.label.clone(),
                "Gold callable has no eligible implementation mutation sites".into(),
            ));
            continue;
        }
        let seed = target.span.start as u64
            ^ target.span.end as u64
            ^ target.module.bytes().fold(0u64, |state, byte| {
                state.wrapping_mul(257) ^ u64::from(byte)
            });
        let sites = sample_indices(target.eligible, MAX_TARGET_MUTANTS, seed);
        let mut killed = 0;
        let mut evaluated = 0;
        for site in sites {
            let mutated = apply_target_mutation(parsed, target, site)?;
            match run_suite(root, pkg, &mutated, budget) {
                Ok((tests, properties, incomplete)) if incomplete.is_empty() => {
                    evaluated += 1;
                    if !tests.iter().all(|(_, passed, _)| *passed)
                        || !properties
                            .iter()
                            .all(|(_, _, counterexample)| counterexample.is_none())
                    {
                        killed += 1;
                    }
                }
                Ok((_, _, incomplete)) => {
                    inadequacies.extend(incomplete.into_iter().map(|(subject, detail)| {
                        (format!("{} mutant {site}: {subject}", target.label), detail)
                    }));
                    break;
                }
                Err(_) => {
                    evaluated += 1;
                    killed += 1;
                }
            }
        }
        reports.push((target.label.clone(), killed, evaluated, target.eligible));
        if !inadequacies.is_empty() {
            break;
        }
    }
    Ok((reports, inadequacies))
}

fn sample_indices(total: usize, cap: usize, seed: u64) -> Vec<usize> {
    let sampled = total.min(cap);
    let mut sites: Vec<usize> = (0..sampled).collect();
    if total <= cap {
        return sites;
    }
    let mut rng = Rng::new(seed);
    for site in cap..total {
        let replacement = (rng.next() % (site as u64 + 1)) as usize;
        if replacement < cap {
            sites[replacement] = site;
        }
    }
    sites.sort_unstable();
    sites
}

fn apply_target_mutation(
    parsed: &[(String, String, Module)],
    target: &GoldTarget,
    site: usize,
) -> Result<Vec<(String, String, Module)>, String> {
    let mut out = parsed.to_vec();
    let mut found = false;
    let mut done = false;
    for (module_name, _, module) in &mut out {
        if module_name != &target.module {
            continue;
        }
        for decl in &mut module.decls {
            if mutate_target_decl(&mut decl.kind, decl.span, target.span, site, &mut done) {
                found = true;
                break;
            }
        }
    }
    if !found || !done {
        return Err(format!(
            "assurance could not apply local mutation site {site} to {}",
            target.label
        ));
    }
    Ok(out)
}

fn mutate_target_decl(
    kind: &mut DeclKind,
    decl_span: sema_core::span::Span,
    span: sema_core::span::Span,
    site: usize,
    done: &mut bool,
) -> bool {
    match kind {
        DeclKind::Def(def) | DeclKind::Provide(def) => mutate_target_fn(def, span, site, done),
        DeclKind::Agent(agent) => mutate_target_fn(&mut agent.callable, span, site, done),
        DeclKind::Circuit(circuit) => mutate_target_fn(&mut circuit.callable, span, site, done),
        DeclKind::Struct(value) => mutate_target_block(&mut value.items, span, site, done),
        DeclKind::Enum(value) => mutate_target_block(&mut value.items, span, site, done),
        DeclKind::Trait(value) | DeclKind::Suite(value) => {
            mutate_target_block(&mut value.body, span, site, done)
        }
        DeclKind::Impl(value) => mutate_target_block(&mut value.items, span, site, done),
        DeclKind::Bridge(value) => mutate_target_block(&mut value.items, span, site, done),
        DeclKind::Operator(operator) => {
            if decl_span == span {
                let mut counter = 0;
                mutate_operator(operator, site, &mut counter, done);
                true
            } else {
                mutate_target_block(&mut operator.body, span, site, done)
            }
        }
        DeclKind::Test { body, .. } => mutate_target_block(body, span, site, done),
        DeclKind::Stmt(statement) => mutate_target_statement(statement, span, site, done),
        _ => false,
    }
}

fn mutate_target_fn(
    def: &mut FnDef,
    span: sema_core::span::Span,
    site: usize,
    done: &mut bool,
) -> bool {
    if def.span == span {
        let mut counter = 0;
        mutate_fn(def, site, &mut counter, done);
        true
    } else {
        mutate_target_block(&mut def.body, span, site, done)
    }
}

fn mutate_target_block(
    block: &mut Block,
    span: sema_core::span::Span,
    site: usize,
    done: &mut bool,
) -> bool {
    for statement in block {
        if mutate_target_statement(statement, span, site, done) {
            return true;
        }
    }
    false
}

fn mutate_target_statement(
    statement: &mut Stmt,
    span: sema_core::span::Span,
    site: usize,
    done: &mut bool,
) -> bool {
    match &mut statement.kind {
        StmtKind::Def(def) => mutate_target_fn(def, span, site, done),
        StmtKind::If { arms, else_ } => {
            for (_, body) in arms {
                if mutate_target_block(body, span, site, done) {
                    return true;
                }
            }
            else_
                .as_mut()
                .is_some_and(|body| mutate_target_block(body, span, site, done))
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => mutate_target_block(body, span, site, done),
        StmtKind::Match { arms, .. } => arms
            .iter_mut()
            .any(|arm| mutate_target_block(&mut arm.body, span, site, done)),
        StmtKind::Expect { body, excepts, .. } => {
            mutate_target_block(body, span, site, done)
                || excepts
                    .iter_mut()
                    .any(|arm| mutate_target_block(&mut arm.body, span, site, done))
        }
        StmtKind::Directive {
            body: Some(body), ..
        } => mutate_target_block(body, span, site, done),
        _ => false,
    }
}

/// Mutation testing: mutate one site at a time, re-run tests + properties, count
/// how many mutants are killed (detected).
fn run_mutation(
    root: &Path,
    pkg: &str,
    parsed: &[(String, String, Module)],
    budget: &mut AssureBudget,
) -> Result<(usize, usize, usize, Vec<(String, String)>), String> {
    let total_sites = count_sites(parsed);
    let sites = sample_mutation_sites(parsed, total_sites);
    let mut killed = 0;
    let mut evaluated = 0;
    let mut inadequacies = Vec::new();
    for site in &sites {
        let mutated = apply_mutation(parsed, *site)?;
        // A mutant is killed if the suite now reports any failure.
        match run_suite(root, pkg, &mutated, budget) {
            Ok((tests, props, incomplete)) if incomplete.is_empty() => {
                evaluated += 1;
                let all_pass = tests.iter().all(|(_, ok, _)| *ok)
                    && props.iter().all(|(_, _, cx)| cx.is_none());
                if !all_pass {
                    killed += 1;
                }
            }
            Ok((_, _, incomplete)) => {
                inadequacies.extend(
                    incomplete
                        .into_iter()
                        .map(|(subject, detail)| (format!("mutant {site}: {subject}"), detail)),
                );
                break;
            }
            // A mutant that fails to build/run is also killed (behavior changed).
            Err(_) => {
                evaluated += 1;
                killed += 1;
            }
        }
    }
    Ok((killed, evaluated, total_sites, inadequacies))
}

fn sample_mutation_sites(parsed: &[(String, String, Module)], total_sites: usize) -> Vec<usize> {
    let sampled = total_sites.min(MAX_MUTANTS);
    let mut sites: Vec<usize> = (0..sampled).collect();
    if total_sites <= MAX_MUTANTS {
        return sites;
    }
    let mut seed = 0xcbf2_9ce4_8422_2325u64;
    for (module, source, _) in parsed {
        for byte in module.bytes().chain(source.bytes()) {
            seed ^= u64::from(byte);
            seed = seed.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    let mut rng = Rng::new(seed);
    for site in MAX_MUTANTS..total_sites {
        let replacement = (rng.next() % (site as u64 + 1)) as usize;
        if replacement < MAX_MUTANTS {
            sites[replacement] = site;
        }
    }
    sites.sort_unstable();
    sites
}

// ---- properties: type-directed input generation ---------------------------

fn has_ensure(block: &Block) -> bool {
    block.iter().any(stmt_has_ensure)
}

fn stmt_has_ensure(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Ensure(_) => true,
        StmtKind::If { arms, else_ } => {
            arms.iter().any(|(_, body)| has_ensure(body)) || else_.as_ref().is_some_and(has_ensure)
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => has_ensure(body),
        StmtKind::Match { arms, .. } => arms.iter().any(|arm| has_ensure(&arm.body)),
        StmtKind::Expect { body, excepts, .. } => {
            has_ensure(body) || excepts.iter().any(|arm| has_ensure(&arm.body))
        }
        StmtKind::Directive {
            body: Some(body), ..
        } => has_ensure(body),
        _ => false,
    }
}

#[derive(Clone)]
enum Gen {
    Int {
        nonnegative: bool,
        min: Option<i64>,
        max: Option<i64>,
    },
    Float {
        min: Option<f64>,
        max: Option<f64>,
    },
    Bool,
    Str {
        min_len: Option<usize>,
        max_len: Option<usize>,
    },
    List {
        item: Box<Gen>,
        min_len: Option<usize>,
        max_len: Option<usize>,
    },
    Dict {
        key: Box<Gen>,
        value: Box<Gen>,
        min_len: Option<usize>,
        max_len: Option<usize>,
    },
    Tuple(Vec<Gen>),
    Option(Box<Gen>),
    Union(Vec<Gen>),
    Embedding,
    Enum {
        name: String,
        variants: Vec<String>,
    },
    Struct {
        name: String,
        module: String,
        decl: Rc<StructDecl>,
        fields: Vec<(String, Gen)>,
    },
}

impl Gen {
    fn generates_hashable_values(&self) -> bool {
        match self {
            Gen::Int { .. }
            | Gen::Float { .. }
            | Gen::Bool
            | Gen::Str { .. }
            | Gen::Enum { .. } => true,
            Gen::Tuple(items) | Gen::Union(items) => {
                !items.is_empty() && items.iter().all(Self::generates_hashable_values)
            }
            Gen::Option(item) => item.generates_hashable_values(),
            Gen::List { .. } | Gen::Dict { .. } | Gen::Embedding | Gen::Struct { .. } => false,
        }
    }

    fn finite_key_capacity(&self) -> Option<usize> {
        match self {
            Gen::Int {
                min: Some(min),
                max: Some(max),
                ..
            } => usize::try_from(i128::from(*max) - i128::from(*min) + 1).ok(),
            Gen::Bool => Some(2),
            Gen::Str {
                min_len: Some(0),
                max_len: Some(0),
            } => Some(1),
            Gen::Tuple(items) => items.iter().try_fold(1usize, |capacity, item| {
                capacity.checked_mul(item.finite_key_capacity()?)
            }),
            Gen::Option(item) => item.finite_key_capacity()?.checked_add(1),
            Gen::Enum { variants, .. } => Some(variants.len()),
            _ => None,
        }
    }

    fn gen(
        &self,
        interp: &mut Interp,
        ctx: &crate::interp::Ctx,
        rng: &mut Rng,
        budget: &mut GenBudget,
    ) -> Result<Value, String> {
        budget.take()?;
        match self {
            Gen::Int {
                nonnegative,
                min,
                max,
            } => {
                let floor = min.unwrap_or(if *nonnegative { 0 } else { -100 });
                let ceiling = max.unwrap_or_else(|| floor.saturating_add(200).max(100));
                if floor > ceiling {
                    return Err(format!(
                        "assurance integer generator has an empty range {floor}..={ceiling}"
                    ));
                }
                let midpoint = ((i128::from(floor) + i128::from(ceiling)) / 2) as i64;
                let boundaries = [floor, midpoint, ceiling];
                Ok(Value::Int(if rng.next() & 1 == 0 {
                    boundaries[(rng.next() as usize) % boundaries.len()]
                } else {
                    rng.range_inclusive(floor, ceiling)
                }))
            }
            Gen::Float { min, max } => {
                let floor = min.unwrap_or(-100.0);
                let ceiling = max.unwrap_or_else(|| (floor + 200.0).max(100.0));
                if !floor.is_finite() || !ceiling.is_finite() || floor > ceiling {
                    return Err(format!(
                        "assurance float generator has an invalid range {floor}..={ceiling}"
                    ));
                }
                let boundaries = [floor, floor + (ceiling - floor) / 2.0, ceiling];
                Ok(Value::Float(if rng.next() & 1 == 0 {
                    boundaries[(rng.next() as usize) % boundaries.len()]
                } else {
                    floor + (ceiling - floor) * rng.frac()
                }))
            }
            Gen::Bool => Ok(Value::Bool(rng.next() & 1 == 0)),
            Gen::Str { min_len, max_len } => {
                let n = generated_len(*min_len, *max_len, rng)?;
                let s: String = (0..n)
                    .map(|_| (b'a' + (rng.next() % 26) as u8) as char)
                    .collect();
                Ok(Value::str(s))
            }
            Gen::List {
                item,
                min_len,
                max_len,
            } => {
                let n = generated_len(*min_len, *max_len, rng)?;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(item.gen(interp, ctx, rng, budget)?);
                }
                Ok(Value::list(items))
            }
            Gen::Dict {
                key,
                value,
                min_len,
                max_len,
            } => {
                let capacity = key.finite_key_capacity();
                if let (Some(min_len), Some(capacity)) = (min_len, capacity) {
                    if *min_len > capacity {
                        return Err(format!(
                            "assurance dictionary requires at least {min_len} distinct keys, but the key domain supports at most {capacity}"
                        ));
                    }
                }
                let effective_max = match (max_len, capacity) {
                    (Some(max_len), Some(capacity)) => Some((*max_len).min(capacity)),
                    (Some(max_len), None) => Some(*max_len),
                    (None, Some(capacity)) => Some(capacity),
                    (None, None) => None,
                };
                let n = generated_len(*min_len, effective_max, rng)?;
                let max_attempts = n.saturating_mul(16).max(16);
                let mut entries = DictVal::new();
                let mut attempts = 0;
                while entries.len() < n {
                    if attempts == max_attempts {
                        return Err(format!(
                            "assurance could not generate {n} distinct dictionary keys after {max_attempts} bounded attempts"
                        ));
                    }
                    attempts += 1;
                    let key = key.gen(interp, ctx, rng, budget)?;
                    let value = value.gen(interp, ctx, rng, budget)?;
                    entries.try_insert(key, value).map_err(|error| {
                        format!("assurance dictionary key generation failed: {error}")
                    })?;
                }
                Ok(Value::Dict(Rc::new(RefCell::new(entries))))
            }
            Gen::Tuple(items) => Ok(Value::tuple(
                items
                    .iter()
                    .map(|item| item.gen(interp, ctx, rng, budget))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            Gen::Option(item) => {
                if rng.next() & 1 == 0 {
                    Ok(Value::None)
                } else {
                    Ok(Value::enum_val(
                        "Option",
                        "Some",
                        vec![item.gen(interp, ctx, rng, budget)?],
                    ))
                }
            }
            Gen::Union(items) => {
                let index = (rng.next() as usize) % items.len();
                items[index].gen(interp, ctx, rng, budget)
            }
            Gen::Embedding => {
                // A bounded, non-empty embedding: fixed width 64 with rng-derived
                // values in [-1, 1] (deterministic under the assure seed).
                let values = (0..64)
                    .map(|_| (rng.next() as f64 / u64::MAX as f64) * 2.0 - 1.0)
                    .collect::<Vec<f64>>();
                Ok(Value::Embedding(Rc::new(values)))
            }
            Gen::Enum { name, variants } => Ok(Value::enum_val(
                name,
                &variants[(rng.next() as usize) % variants.len()],
                Vec::new(),
            )),
            Gen::Struct {
                name,
                module,
                decl,
                fields,
            } => {
                let mut last_invariant = String::new();
                for _ in 0..MAX_STRUCT_ATTEMPTS {
                    let mut values = std::collections::BTreeMap::new();
                    for (field, gen) in fields {
                        values.insert(field.clone(), gen.gen(interp, ctx, rng, budget)?);
                    }
                    match interp.parse_struct_json_decl(
                        ctx,
                        decl.clone(),
                        module,
                        Value::dict(values),
                    ) {
                        Value::Enum(result)
                            if result.enum_name == "Result" && result.variant == "Ok" =>
                        {
                            return result.payload.first().cloned().ok_or_else(|| {
                                format!("assurance parser returned an empty Ok for `{name}`")
                            })
                        }
                        Value::Enum(result)
                            if result.enum_name == "Result" && result.variant == "Err" =>
                        {
                            last_invariant = result
                                .payload
                                .first()
                                .map(Value::display)
                                .unwrap_or_else(|| "typed parse rejected the value".to_string())
                        }
                        value => {
                            return Err(format!(
                                "assurance parser returned {} instead of Result for `{name}`",
                                value.type_name()
                            ))
                        }
                    }
                }
                Err(format!(
                    "assurance could not generate a valid `{name}` after {MAX_STRUCT_ATTEMPTS} bounded attempts: {last_invariant}"
                ))
            }
        }
    }
}

fn generated_len(
    min_len: Option<usize>,
    max_len: Option<usize>,
    rng: &mut Rng,
) -> Result<usize, String> {
    let floor = min_len.unwrap_or(0);
    let ceiling = max_len.unwrap_or_else(|| floor.saturating_add(7).max(7));
    if floor > ceiling || ceiling > MAX_GEN_SEQUENCE_LEN {
        return Err(format!(
            "assurance sequence generator requires length {floor}..={ceiling}; supported maximum is {MAX_GEN_SEQUENCE_LEN}"
        ));
    }
    Ok(if floor == ceiling {
        floor
    } else {
        floor + (rng.next() as usize % (ceiling - floor + 1))
    })
}

#[derive(Clone, Copy)]
enum ConstraintTarget {
    Value,
    Length,
}

fn constrain_gen(gen: &mut Gen, name: &str, expr: &Expr) -> Result<(), String> {
    let ExprKind::Binary { op, left, right } = &expr.kind else {
        return Ok(());
    };
    if *op == BinOp::And {
        constrain_gen(gen, name, left)?;
        return constrain_gen(gen, name, right);
    }
    if let Some(target) = constraint_target(left, name) {
        return apply_constraint(gen, target, *op, right);
    }
    if let Some(target) = constraint_target(right, name) {
        return apply_constraint(gen, target, reverse_comparison(*op), left);
    }
    Ok(())
}

fn constraint_target(expr: &Expr, name: &str) -> Option<ConstraintTarget> {
    match &expr.kind {
        ExprKind::Name(candidate) if candidate == name => Some(ConstraintTarget::Value),
        ExprKind::Attr { obj, name: field }
            if field == name && matches!(&obj.kind, ExprKind::Name(root) if root == "self") =>
        {
            Some(ConstraintTarget::Value)
        }
        ExprKind::Call { func, args }
            if args.kwargs.is_empty()
                && args.args.len() == 1
                && matches!(&func.kind, ExprKind::Name(callee) if callee == "len")
                && constraint_target(&args.args[0], name).is_some() =>
        {
            Some(ConstraintTarget::Length)
        }
        _ => None,
    }
}

fn reverse_comparison(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Gt,
        BinOp::LtEq => BinOp::GtEq,
        BinOp::Gt => BinOp::Lt,
        BinOp::GtEq => BinOp::LtEq,
        other => other,
    }
}

fn apply_constraint(
    gen: &mut Gen,
    target: ConstraintTarget,
    op: BinOp,
    literal: &Expr,
) -> Result<(), String> {
    match target {
        ConstraintTarget::Length => {
            let Some(value) = integer_literal(literal) else {
                return Ok(());
            };
            let value = usize::try_from(value)
                .map_err(|_| "assurance length constraint cannot be negative".to_string())?;
            let (min_len, max_len) = match gen {
                Gen::Str {
                    min_len, max_len, ..
                }
                | Gen::List {
                    min_len, max_len, ..
                }
                | Gen::Dict {
                    min_len, max_len, ..
                } => (min_len, max_len),
                _ => return Ok(()),
            };
            apply_usize_bounds(min_len, max_len, op, value)
        }
        ConstraintTarget::Value => match gen {
            Gen::Int { min, max, .. } => {
                let Some(value) = integer_literal(literal) else {
                    return Ok(());
                };
                apply_i64_bounds(min, max, op, value)
            }
            Gen::Float { min, max } => {
                let Some(value) = float_literal(literal) else {
                    return Ok(());
                };
                apply_f64_bounds(min, max, op, value)
            }
            _ => Ok(()),
        },
    }
}

fn integer_literal(expr: &Expr) -> Option<i64> {
    match expr.kind {
        ExprKind::Lit(Lit::Int(value)) => Some(value),
        _ => None,
    }
}

fn float_literal(expr: &Expr) -> Option<f64> {
    match expr.kind {
        ExprKind::Lit(Lit::Int(value)) => Some(value as f64),
        ExprKind::Lit(Lit::Float(value)) => Some(value),
        _ => None,
    }
}

fn apply_usize_bounds(
    min: &mut Option<usize>,
    max: &mut Option<usize>,
    op: BinOp,
    value: usize,
) -> Result<(), String> {
    match op {
        BinOp::Eq => {
            update_min(min, value);
            update_max(max, value);
        }
        BinOp::Gt => update_min(
            min,
            value
                .checked_add(1)
                .ok_or_else(|| "assurance length lower bound overflowed".to_string())?,
        ),
        BinOp::GtEq => update_min(min, value),
        BinOp::Lt => update_max(
            max,
            value
                .checked_sub(1)
                .ok_or_else(|| "assurance length constraint is unsatisfiable".to_string())?,
        ),
        BinOp::LtEq => update_max(max, value),
        _ => {}
    }
    Ok(())
}

fn apply_i64_bounds(
    min: &mut Option<i64>,
    max: &mut Option<i64>,
    op: BinOp,
    value: i64,
) -> Result<(), String> {
    match op {
        BinOp::Eq => {
            update_min(min, value);
            update_max(max, value);
        }
        BinOp::Gt => update_min(
            min,
            value
                .checked_add(1)
                .ok_or_else(|| "assurance integer lower bound overflowed".to_string())?,
        ),
        BinOp::GtEq => update_min(min, value),
        BinOp::Lt => update_max(
            max,
            value
                .checked_sub(1)
                .ok_or_else(|| "assurance integer upper bound overflowed".to_string())?,
        ),
        BinOp::LtEq => update_max(max, value),
        _ => {}
    }
    Ok(())
}

fn apply_f64_bounds(
    min: &mut Option<f64>,
    max: &mut Option<f64>,
    op: BinOp,
    value: f64,
) -> Result<(), String> {
    if !value.is_finite() {
        return Err("assurance float constraint must be finite".to_string());
    }
    let step = value.abs().max(1.0) * f64::EPSILON;
    match op {
        BinOp::Eq => {
            update_f64_min(min, value);
            update_f64_max(max, value);
        }
        BinOp::Gt => update_f64_min(min, value + step),
        BinOp::GtEq => update_f64_min(min, value),
        BinOp::Lt => update_f64_max(max, value - step),
        BinOp::LtEq => update_f64_max(max, value),
        _ => {}
    }
    Ok(())
}

fn update_min<T: Copy + Ord>(bound: &mut Option<T>, value: T) {
    *bound = Some(bound.map_or(value, |current| current.max(value)));
}

fn update_max<T: Copy + Ord>(bound: &mut Option<T>, value: T) {
    *bound = Some(bound.map_or(value, |current| current.min(value)));
}

fn update_f64_min(bound: &mut Option<f64>, value: f64) {
    *bound = Some(bound.map_or(value, |current| current.max(value)));
}

fn update_f64_max(bound: &mut Option<f64>, value: f64) {
    *bound = Some(bound.map_or(value, |current| current.min(value)));
}

struct GenBudget {
    remaining: usize,
}

impl GenBudget {
    fn new() -> Self {
        Self {
            remaining: MAX_GEN_VALUES_PER_CASE,
        }
    }

    fn take(&mut self) -> Result<(), String> {
        self.remaining = self.remaining.checked_sub(1).ok_or_else(|| {
            format!(
                "assurance input generation exceeded the {MAX_GEN_VALUES_PER_CASE}-value per-case resource limit"
            )
        })?;
        Ok(())
    }
}

fn param_gens(
    f: &FnDef,
    module: &str,
    parsed: &[(String, String, Module)],
) -> Result<Vec<Gen>, String> {
    param_gens_from(f, module, parsed, 0)
}

fn param_gens_from(
    f: &FnDef,
    module: &str,
    parsed: &[(String, String, Module)],
    skip: usize,
) -> Result<Vec<Gen>, String> {
    let mut gens = Vec::new();
    for p in f.params.iter().skip(skip) {
        if !matches!(p.kind, ParamKind::Normal) {
            return Err(format!(
                "assurance cannot generate inputs for variadic parameter `{}`",
                p.name
            ));
        }
        let ty = p.ty.as_ref().ok_or_else(|| {
            format!(
                "assurance cannot generate inputs for untyped parameter `{}`",
                p.name
            )
        })?;
        let mut stack = Vec::new();
        let mut nodes = 0;
        let mut gen =
            gen_for_type(ty, module, parsed, &mut stack, &mut nodes, 0).map_err(|detail| {
                format!(
                    "assurance cannot generate inputs for parameter `{}`: {detail}",
                    p.name
                )
            })?;
        for statement in callable_signature_preamble(&f.body) {
            if let StmtKind::Require(requirement) = &statement.kind {
                constrain_gen(&mut gen, &p.name, requirement)?;
            }
        }
        gens.push(gen);
    }
    Ok(gens)
}

fn gen_for_type(
    ty: &Type,
    module: &str,
    parsed: &[(String, String, Module)],
    stack: &mut Vec<String>,
    nodes: &mut usize,
    depth: usize,
) -> Result<Gen, String> {
    if depth > MAX_GEN_DEPTH {
        return Err(format!(
            "type nesting exceeds the {MAX_GEN_DEPTH}-level assurance limit"
        ));
    }
    *nodes = nodes
        .checked_add(1)
        .ok_or_else(|| "type generator node count overflow".to_string())?;
    if *nodes > MAX_GEN_NODES {
        return Err(format!(
            "type graph exceeds the {MAX_GEN_NODES}-node assurance limit"
        ));
    }
    match &ty.kind {
        TypeKind::None => Err("the `None` type has no varying input domain".to_string()),
        TypeKind::Fn { .. } => Err("function-valued inputs are unsupported".to_string()),
        TypeKind::Tuple(items) => Ok(Gen::Tuple(
            items
                .iter()
                .map(|item| gen_for_type(item, module, parsed, stack, nodes, depth + 1))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        TypeKind::Union(items) => Ok(Gen::Union(
            items
                .iter()
                .map(|item| gen_for_type(item, module, parsed, stack, nodes, depth + 1))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        TypeKind::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or_default();
            match name {
                "int" | "Int" | "ZZ" | "i8" | "i16" | "i32" | "i64" => Ok(Gen::Int {
                    nonnegative: false,
                    min: None,
                    max: None,
                }),
                "u8" | "u16" | "u32" | "u64" => Ok(Gen::Int {
                    nonnegative: true,
                    min: Some(0),
                    max: None,
                }),
                "float" | "f8" | "f16" | "bf16" | "f32" | "f64" => Ok(Gen::Float {
                    min: None,
                    max: None,
                }),
                "bool" => Ok(Gen::Bool),
                "str" | "String" => Ok(Gen::Str {
                    min_len: None,
                    max_len: None,
                }),
                "list" | "List" if args.len() == 1 => Ok(Gen::List {
                    item: Box::new(gen_for_type(
                        &args[0],
                        module,
                        parsed,
                        stack,
                        nodes,
                        depth + 1,
                    )?),
                    min_len: None,
                    max_len: None,
                }),
                "dict" | "Dict" | "Map" if args.len() == 2 => {
                    let key = gen_for_type(&args[0], module, parsed, stack, nodes, depth + 1)?;
                    if !key.generates_hashable_values() {
                        return Err(
                            "unsupported dictionary key domain; assurance supports scalar, tuple, option, union, and payload-free enum keys"
                                .to_string(),
                        );
                    }
                    Ok(Gen::Dict {
                        key: Box::new(key),
                        value: Box::new(gen_for_type(
                            &args[1],
                            module,
                            parsed,
                            stack,
                            nodes,
                            depth + 1,
                        )?),
                        min_len: None,
                        max_len: None,
                    })
                }
                "Option" if args.len() == 1 => Ok(Gen::Option(Box::new(gen_for_type(
                    &args[0],
                    module,
                    parsed,
                    stack,
                    nodes,
                    depth + 1,
                )?))),
                _ if resolve_struct(parsed, module, path).is_some() => {
                    let (decl_module, decl) = resolve_struct(parsed, module, path)
                        .expect("guard established the module-local struct declaration");
                    let identity = format!("{decl_module}::{name}");
                    if stack.iter().any(|entry| entry == &identity) {
                        return Err(format!(
                            "recursive struct domain `{identity}` is unsupported"
                        ));
                    }
                    stack.push(identity);
                    let fields = decl
                        .fields
                        .iter()
                        .map(|field| {
                            let mut gen = gen_for_type(
                                &field.ty,
                                &decl_module,
                                parsed,
                                stack,
                                nodes,
                                depth + 1,
                            )?;
                            if let Some(refinement) = &field.where_ {
                                constrain_gen(&mut gen, "value", refinement)?;
                            }
                            for item in &decl.items {
                                if let StmtKind::Invariant(invariant) = &item.kind {
                                    constrain_gen(&mut gen, &field.name, invariant)?;
                                }
                            }
                            Ok((field.name.clone(), gen))
                        })
                        .collect::<Result<Vec<_>, String>>();
                    stack.pop();
                    Ok(Gen::Struct {
                        name: name.to_string(),
                        module: decl_module,
                        decl: Rc::new(decl.clone()),
                        fields: fields?,
                    })
                }
                _ if resolve_enum(parsed, module, path).is_some() => {
                    let (_, decl) = resolve_enum(parsed, module, path)
                        .expect("guard established the module-local enum declaration");
                    if decl.variants.is_empty() {
                        return Err(format!("enum domain `{name}` has no variants"));
                    }
                    if decl
                        .variants
                        .iter()
                        .any(|variant| !variant.params.is_empty())
                    {
                        return Err(format!("payload enum domain `{name}` is not yet supported"));
                    }
                    Ok(Gen::Enum {
                        name: name.to_string(),
                        variants: decl
                            .variants
                            .iter()
                            .map(|variant| variant.name.clone())
                            .collect(),
                    })
                }
                "Embedding" if args.is_empty() => Ok(Gen::Embedding),
                _ => Err(format!("unsupported type `{name}`")),
            }
        }
    }
}

fn resolve_struct<'a>(
    parsed: &'a [(String, String, Module)],
    current_module: &str,
    path: &[String],
) -> Option<(String, &'a StructDecl)> {
    resolve_type_decl(parsed, current_module, path, |decl| match &decl.kind {
        DeclKind::Struct(value) => Some(value.as_ref()),
        _ => None,
    })
}

fn resolve_enum<'a>(
    parsed: &'a [(String, String, Module)],
    current_module: &str,
    path: &[String],
) -> Option<(String, &'a EnumDecl)> {
    resolve_type_decl(parsed, current_module, path, |decl| match &decl.kind {
        DeclKind::Enum(value) => Some(value.as_ref()),
        _ => None,
    })
}

fn resolve_type_decl<'a, T>(
    parsed: &'a [(String, String, Module)],
    current_module: &str,
    path: &[String],
    pick: impl Fn(&'a Decl) -> Option<&'a T>,
) -> Option<(String, &'a T)> {
    let name = path.last()?;
    let find = |module_query: &str, declaration_name: &str| {
        find_type_in_module(parsed, module_query, declaration_name, &pick)
    };
    if path.len() == 1 {
        if let Some(found) = find(current_module, name) {
            return Some(found);
        }
    }

    let (_, _, current) = unique_module(parsed, current_module)?;
    for decl in &current.decls {
        let DeclKind::Import {
            module,
            names,
            alias,
            membrane,
            ..
        } = &decl.kind
        else {
            continue;
        };
        if !membrane.is_empty() {
            continue;
        }
        let source = module.join(".");
        match names {
            Some(imported) if path.len() == 1 => {
                for (original, imported_alias) in imported {
                    let bound = imported_alias.as_ref().unwrap_or(original);
                    if bound == name {
                        return find(&source, original);
                    }
                }
            }
            None if path.len() > 1 => {
                let bound = alias.as_ref().or_else(|| module.last()).map(String::as_str);
                if bound == path.first().map(String::as_str) {
                    return find(&source, name);
                }
            }
            _ => {}
        }
    }
    if path.len() > 1 {
        let qualifier = path[..path.len() - 1].join(".");
        if let Some(found) = find(&qualifier, name) {
            return Some(found);
        }
    }
    None
}

fn find_type_in_module<'a, T>(
    parsed: &'a [(String, String, Module)],
    module_query: &str,
    name: &str,
    pick: &impl Fn(&'a Decl) -> Option<&'a T>,
) -> Option<(String, &'a T)> {
    let (module_name, _, module) = unique_module(parsed, module_query)?;
    module.decls.iter().find_map(|decl| {
        let declaration_name = match &decl.kind {
            DeclKind::Struct(candidate) => &candidate.name,
            DeclKind::Enum(candidate) => &candidate.name,
            _ => return None,
        };
        if declaration_name != name {
            return None;
        }
        pick(decl).map(|value| (module_name.clone(), value))
    })
}

fn unique_module<'a>(
    parsed: &'a [(String, String, Module)],
    module_query: &str,
) -> Option<&'a (String, String, Module)> {
    let leaf = module_query.rsplit('.').next().unwrap_or(module_query);
    let mut candidates = parsed.iter().filter(|(module, _, _)| {
        module == module_query || module == leaf || module.ends_with(&format!(".{module_query}"))
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// A tiny deterministic PRNG (xorshift) — no external dep, reproducible.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn range_inclusive(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
        (i128::from(lo) + (u128::from(self.next()) % span) as i128) as i64
    }
    fn frac(&mut self) -> f64 {
        (self.next() % 1000) as f64 / 1000.0
    }
}

// ---- mutation: point mutations over function bodies -----------------------

/// Count the mutable sites across all module ASTs (binary ops + int/bool
/// literals inside function bodies).
fn count_sites(parsed: &[(String, String, Module)]) -> usize {
    let mut n = 0;
    for (_, _, m) in parsed {
        for decl in &m.decls {
            count_decl(&decl.kind, &mut n);
        }
    }
    n
}

fn count_decl(kind: &DeclKind, n: &mut usize) {
    match kind {
        DeclKind::Def(def) | DeclKind::Provide(def) => count_fn(def, n),
        DeclKind::Agent(agent) => count_fn(&agent.callable, n),
        DeclKind::Circuit(circuit) => count_fn(&circuit.callable, n),
        DeclKind::Struct(value) => {
            for field in &value.fields {
                if let Some(default) = &field.default {
                    count_expr(default, n);
                }
            }
            count_nested_defs(&value.items, n);
        }
        DeclKind::Enum(value) => {
            for variant in &value.variants {
                for parameter in &variant.params {
                    if let Some(default) = &parameter.default {
                        count_expr(default, n);
                    }
                }
            }
            count_nested_defs(&value.items, n);
        }
        DeclKind::Trait(value) | DeclKind::Suite(value) => count_nested_defs(&value.body, n),
        DeclKind::Impl(value) => count_nested_defs(&value.items, n),
        DeclKind::Bridge(value) => count_nested_defs(&value.items, n),
        DeclKind::Operator(operator) => count_operator(operator, n),
        DeclKind::Stmt(stmt) => count_stmt(stmt, n),
        _ => {}
    }
}

fn count_fn(def: &FnDef, n: &mut usize) {
    for parameter in &def.params {
        if let Some(default) = &parameter.default {
            count_expr(default, n);
        }
    }
    count_block(&def.body, n);
}

fn count_operator(operator: &OperatorDecl, n: &mut usize) {
    for parameter in &operator.params {
        if let Some(default) = &parameter.default {
            count_expr(default, n);
        }
    }
    count_block(&operator.body, n);
}

fn count_nested_defs(block: &Block, n: &mut usize) {
    for statement in block {
        match &statement.kind {
            StmtKind::Def(def) => count_fn(def, n),
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    count_nested_defs(body, n);
                }
                if let Some(body) = else_ {
                    count_nested_defs(body, n);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => count_nested_defs(body, n),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    count_nested_defs(&arm.body, n);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                count_nested_defs(body, n);
                for arm in excepts {
                    count_nested_defs(&arm.body, n);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => count_nested_defs(body, n),
            _ => {}
        }
    }
}

/// Produce a mutated copy of the project with the `target`-th site flipped.
fn apply_mutation(
    parsed: &[(String, String, Module)],
    target: usize,
) -> Result<Vec<(String, String, Module)>, String> {
    let mut out = parsed.to_vec();
    let mut counter = 0usize;
    let mut done = false;
    mutate_declarations(&mut out, target, &mut counter, &mut done);
    if !done {
        return Err(format!(
            "assurance mutation traversal could not apply eligible site {target}"
        ));
    }
    Ok(out)
}

fn count_block(block: &Block, n: &mut usize) {
    for s in block {
        count_stmt(s, n);
    }
}

fn count_stmt(s: &Stmt, n: &mut usize) {
    match &s.kind {
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) | StmtKind::Yield(e) => count_expr(e, n),
        StmtKind::Assign { target, value, .. } => {
            count_assign_target(target, n);
            count_expr(value, n);
        }
        StmtKind::If { arms, else_ } => {
            for (c, b) in arms {
                count_expr(c, n);
                count_block(b, n);
            }
            if let Some(b) = else_ {
                count_block(b, n);
            }
        }
        StmtKind::While { cond, body } => {
            count_expr(cond, n);
            count_block(body, n);
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            count_expr(cond, n);
            if let Some(m) = max_iters {
                count_expr(m, n);
            }
            count_block(body, n);
        }
        StmtKind::For { iter, body, .. } => {
            count_expr(iter, n);
            count_block(body, n);
        }
        StmtKind::Match { scrutinee, arms } => {
            count_expr(scrutinee, n);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    count_expr(guard, n);
                }
                count_block(&arm.body, n);
            }
        }
        StmtKind::With { head, body } => {
            count_with_head(head, n);
            count_block(body, n);
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            count_expect_head(head, n);
            count_block(body, n);
            for arm in excepts {
                count_block(&arm.body, n);
            }
        }
        StmtKind::Emit { args, .. } => count_call_args(args, n),
        StmtKind::Breakpoint { when: Some(when) } => count_expr(when, n),
        StmtKind::Def(def) => count_fn(def, n),
        StmtKind::Directive {
            body: Some(body), ..
        } => {
            count_block(body, n);
        }
        // Contracts and checks are specification oracles, never implementation
        // mutation sites.
        StmtKind::Require(_)
        | StmtKind::Ensure(_)
        | StmtKind::Invariant(_)
        | StmtKind::Check(_) => {}
        _ => {}
    }
}

fn count_assign_target(target: &AssignTarget, n: &mut usize) {
    if let AssignTarget::Expr(expr) = target {
        count_expr(expr, n);
    }
}

fn count_with_head(head: &WithHead, n: &mut usize) {
    match head {
        WithHead::Policy(value) | WithHead::Bind { value, .. } | WithHead::Expr { value, .. } => {
            count_expr(value, n)
        }
    }
}

fn count_expect_head(head: &ExpectHead, n: &mut usize) {
    match head {
        ExpectHead::Bind { value, .. } | ExpectHead::Expr(value) => count_expr(value, n),
    }
}

fn count_call_args(args: &CallArgs, n: &mut usize) {
    for value in &args.args {
        count_expr(value, n);
    }
    for (_, value) in &args.kwargs {
        count_expr(value, n);
    }
}

fn count_expr(e: &Expr, n: &mut usize) {
    match &e.kind {
        ExprKind::Binary { op, left, right } => {
            if mutate_binop(*op).is_some() {
                *n += 1;
            }
            count_expr(left, n);
            count_expr(right, n);
        }
        ExprKind::Lit(Lit::Int(_)) | ExprKind::Lit(Lit::Bool(_)) => *n += 1,
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Expr { expr, .. } = part {
                    count_expr(expr, n);
                }
            }
        }
        ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => {
            for value in values {
                count_expr(value, n);
            }
        }
        ExprKind::Dict(entries) => {
            for (key, value) in entries {
                count_expr(key, n);
                count_expr(value, n);
            }
        }
        ExprKind::Attr { obj, .. }
        | ExprKind::Unary { expr: obj, .. }
        | ExprKind::Try(obj)
        | ExprKind::ParallelComprehension(obj)
        | ExprKind::Spawn(obj)
        | ExprKind::Spread(obj) => count_expr(obj, n),
        ExprKind::Index { obj, index } | ExprKind::SemIndex { obj, query: index } => {
            count_expr(obj, n);
            count_expr(index, n);
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            count_expr(obj, n);
            for value in [start, stop, step].into_iter().flatten() {
                count_expr(value, n);
            }
        }
        ExprKind::Call { func, args } => {
            count_expr(func, n);
            count_call_args(args, n);
        }
        ExprKind::Sim { left, right, with } => {
            count_expr(left, n);
            count_expr(right, n);
            for (_, value) in with {
                count_expr(value, n);
            }
        }
        ExprKind::Tap { value, sink } => {
            count_expr(value, n);
            count_expr(sink, n);
        }
        ExprKind::Cond { then, cond, else_ } => {
            count_expr(then, n);
            count_expr(cond, n);
            count_expr(else_, n);
        }
        ExprKind::Is { value, .. } => count_expr(value, n),
        ExprKind::Lambda { body, .. } => count_expr(body, n),
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            by,
            opts,
            ..
        } => {
            count_expr(iterable, n);
            if let Some(value) = init {
                count_expr(value, n);
            }
            count_expr(lambda, n);
            if let Some(value) = by {
                count_expr(value, n);
            }
            for (_, value) in opts {
                count_expr(value, n);
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            iter,
            cond,
            ..
        } => {
            count_expr(key, n);
            if let Some(value) = value {
                count_expr(value, n);
            }
            count_expr(iter, n);
            if let Some(cond) = cond {
                count_expr(cond, n);
            }
        }
        ExprKind::Validate { value, body } => {
            count_expr(value, n);
            count_block(body, n);
        }
        ExprKind::Semantics(args) => count_call_args(args, n),
        ExprKind::Name(_) | ExprKind::Lit(_) | ExprKind::SqlString(_) | ExprKind::Inject { .. } => {
        }
    }
}

fn mutate_assign_target(
    target_value: &mut AssignTarget,
    target: usize,
    counter: &mut usize,
    done: &mut bool,
) {
    if let AssignTarget::Expr(expr) = target_value {
        mutate_expr(expr, target, counter, done);
    }
}

fn mutate_with_head(head: &mut WithHead, target: usize, counter: &mut usize, done: &mut bool) {
    match head {
        WithHead::Policy(value) | WithHead::Bind { value, .. } | WithHead::Expr { value, .. } => {
            mutate_expr(value, target, counter, done)
        }
    }
}

fn mutate_expect_head(head: &mut ExpectHead, target: usize, counter: &mut usize, done: &mut bool) {
    match head {
        ExpectHead::Bind { value, .. } | ExpectHead::Expr(value) => {
            mutate_expr(value, target, counter, done)
        }
    }
}

fn mutate_call_args(args: &mut CallArgs, target: usize, counter: &mut usize, done: &mut bool) {
    for value in &mut args.args {
        mutate_expr(value, target, counter, done);
    }
    for (_, value) in &mut args.kwargs {
        mutate_expr(value, target, counter, done);
    }
}

fn mutate_block(block: &mut Block, target: usize, counter: &mut usize, done: &mut bool) {
    for s in block {
        if *done {
            return;
        }
        mutate_stmt(s, target, counter, done);
    }
}

fn mutate_stmt(s: &mut Stmt, target: usize, counter: &mut usize, done: &mut bool) {
    match &mut s.kind {
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) | StmtKind::Yield(e) => {
            mutate_expr(e, target, counter, done)
        }
        StmtKind::Assign {
            target: assign_target,
            value,
            ..
        } => {
            mutate_assign_target(assign_target, target, counter, done);
            mutate_expr(value, target, counter, done);
        }
        StmtKind::If { arms, else_ } => {
            for (c, b) in arms {
                mutate_expr(c, target, counter, done);
                mutate_block(b, target, counter, done);
            }
            if let Some(b) = else_ {
                mutate_block(b, target, counter, done);
            }
        }
        StmtKind::LoopUntil {
            cond,
            max_iters,
            body,
        } => {
            mutate_expr(cond, target, counter, done);
            if let Some(m) = max_iters {
                mutate_expr(m, target, counter, done);
            }
            mutate_block(body, target, counter, done);
        }
        StmtKind::While { cond, body } => {
            mutate_expr(cond, target, counter, done);
            mutate_block(body, target, counter, done);
        }
        StmtKind::For { iter, body, .. } => {
            mutate_expr(iter, target, counter, done);
            mutate_block(body, target, counter, done);
        }
        StmtKind::Match { scrutinee, arms } => {
            mutate_expr(scrutinee, target, counter, done);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    mutate_expr(guard, target, counter, done);
                }
                mutate_block(&mut arm.body, target, counter, done);
            }
        }
        StmtKind::With { head, body } => {
            mutate_with_head(head, target, counter, done);
            mutate_block(body, target, counter, done);
        }
        StmtKind::Expect {
            head,
            body,
            excepts,
        } => {
            mutate_expect_head(head, target, counter, done);
            mutate_block(body, target, counter, done);
            for arm in excepts {
                mutate_block(&mut arm.body, target, counter, done);
            }
        }
        StmtKind::Emit { args, .. } => mutate_call_args(args, target, counter, done),
        StmtKind::Breakpoint { when: Some(when) } => mutate_expr(when, target, counter, done),
        StmtKind::Def(def) => mutate_fn(def, target, counter, done),
        StmtKind::Directive {
            body: Some(body), ..
        } => {
            mutate_block(body, target, counter, done);
        }
        StmtKind::Require(_)
        | StmtKind::Ensure(_)
        | StmtKind::Invariant(_)
        | StmtKind::Check(_) => {}
        _ => {}
    }
}

fn mutate_expr(e: &mut Expr, target: usize, counter: &mut usize, done: &mut bool) {
    if *done {
        return;
    }
    match &mut e.kind {
        ExprKind::Binary { op, left, right } => {
            if let Some(new_op) = mutate_binop(*op) {
                if *counter == target {
                    *op = new_op;
                    *done = true;
                    return;
                }
                *counter += 1;
            }
            mutate_expr(left, target, counter, done);
            mutate_expr(right, target, counter, done);
        }
        ExprKind::Lit(Lit::Int(v)) => {
            if *counter == target {
                *v = v.checked_add(1).unwrap_or(i64::MAX - 1);
                *done = true;
                return;
            }
            *counter += 1;
        }
        ExprKind::Lit(Lit::Bool(b)) => {
            if *counter == target {
                *b = !*b;
                *done = true;
                return;
            }
            *counter += 1;
        }
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Expr { expr, .. } = part {
                    mutate_expr(expr, target, counter, done);
                }
            }
        }
        ExprKind::List(values) | ExprKind::Tuple(values) | ExprKind::Set(values) => {
            for value in values {
                mutate_expr(value, target, counter, done);
            }
        }
        ExprKind::Dict(entries) => {
            for (key, value) in entries {
                mutate_expr(key, target, counter, done);
                mutate_expr(value, target, counter, done);
            }
        }
        ExprKind::Attr { obj, .. }
        | ExprKind::Unary { expr: obj, .. }
        | ExprKind::Try(obj)
        | ExprKind::ParallelComprehension(obj)
        | ExprKind::Spawn(obj)
        | ExprKind::Spread(obj) => mutate_expr(obj, target, counter, done),
        ExprKind::Index { obj, index } | ExprKind::SemIndex { obj, query: index } => {
            mutate_expr(obj, target, counter, done);
            mutate_expr(index, target, counter, done);
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            mutate_expr(obj, target, counter, done);
            for value in [start, stop, step].into_iter().flatten() {
                mutate_expr(value, target, counter, done);
            }
        }
        ExprKind::Call { func, args } => {
            mutate_expr(func, target, counter, done);
            mutate_call_args(args, target, counter, done);
        }
        ExprKind::Sim { left, right, with } => {
            mutate_expr(left, target, counter, done);
            mutate_expr(right, target, counter, done);
            for (_, value) in with {
                mutate_expr(value, target, counter, done);
            }
        }
        ExprKind::Tap { value, sink } => {
            mutate_expr(value, target, counter, done);
            mutate_expr(sink, target, counter, done);
        }
        ExprKind::Cond { then, cond, else_ } => {
            mutate_expr(then, target, counter, done);
            mutate_expr(cond, target, counter, done);
            mutate_expr(else_, target, counter, done);
        }
        ExprKind::Is { value, .. } => mutate_expr(value, target, counter, done),
        ExprKind::Lambda { body, .. } => mutate_expr(body, target, counter, done),
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            by,
            opts,
            ..
        } => {
            mutate_expr(iterable, target, counter, done);
            if let Some(value) = init {
                mutate_expr(value, target, counter, done);
            }
            mutate_expr(lambda, target, counter, done);
            if let Some(value) = by {
                mutate_expr(value, target, counter, done);
            }
            for (_, value) in opts {
                mutate_expr(value, target, counter, done);
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            iter,
            cond,
            ..
        } => {
            mutate_expr(key, target, counter, done);
            if let Some(value) = value {
                mutate_expr(value, target, counter, done);
            }
            mutate_expr(iter, target, counter, done);
            if let Some(cond) = cond {
                mutate_expr(cond, target, counter, done);
            }
        }
        ExprKind::Validate { value, body } => {
            mutate_expr(value, target, counter, done);
            mutate_block(body, target, counter, done);
        }
        ExprKind::Semantics(args) => mutate_call_args(args, target, counter, done),
        ExprKind::Name(_) | ExprKind::Lit(_) | ExprKind::SqlString(_) | ExprKind::Inject { .. } => {
        }
    }
}

fn mutate_declarations(
    parsed: &mut [(String, String, Module)],
    target: usize,
    counter: &mut usize,
    done: &mut bool,
) {
    for (_, _, module) in parsed {
        for decl in &mut module.decls {
            match &mut decl.kind {
                DeclKind::Def(def) | DeclKind::Provide(def) => {
                    mutate_fn(def, target, counter, done)
                }
                DeclKind::Agent(agent) => mutate_fn(&mut agent.callable, target, counter, done),
                DeclKind::Circuit(circuit) => {
                    mutate_fn(&mut circuit.callable, target, counter, done)
                }
                DeclKind::Struct(value) => {
                    for field in &mut value.fields {
                        if let Some(default) = &mut field.default {
                            mutate_expr(default, target, counter, done);
                        }
                    }
                    mutate_nested_defs(&mut value.items, target, counter, done);
                }
                DeclKind::Enum(value) => {
                    for variant in &mut value.variants {
                        for parameter in &mut variant.params {
                            if let Some(default) = &mut parameter.default {
                                mutate_expr(default, target, counter, done);
                            }
                        }
                    }
                    mutate_nested_defs(&mut value.items, target, counter, done);
                }
                DeclKind::Trait(value) | DeclKind::Suite(value) => {
                    mutate_nested_defs(&mut value.body, target, counter, done)
                }
                DeclKind::Impl(value) => {
                    mutate_nested_defs(&mut value.items, target, counter, done)
                }
                DeclKind::Bridge(value) => {
                    mutate_nested_defs(&mut value.items, target, counter, done)
                }
                DeclKind::Operator(operator) => mutate_operator(operator, target, counter, done),
                DeclKind::Stmt(stmt) => mutate_stmt(stmt, target, counter, done),
                _ => {}
            }
        }
    }
}

fn mutate_fn(def: &mut FnDef, target: usize, counter: &mut usize, done: &mut bool) {
    for parameter in &mut def.params {
        if let Some(default) = &mut parameter.default {
            mutate_expr(default, target, counter, done);
        }
    }
    mutate_block(&mut def.body, target, counter, done);
}

fn mutate_operator(
    operator: &mut OperatorDecl,
    target: usize,
    counter: &mut usize,
    done: &mut bool,
) {
    for parameter in &mut operator.params {
        if let Some(default) = &mut parameter.default {
            mutate_expr(default, target, counter, done);
        }
    }
    mutate_block(&mut operator.body, target, counter, done);
}

fn mutate_nested_defs(block: &mut Block, target: usize, counter: &mut usize, done: &mut bool) {
    for statement in block {
        match &mut statement.kind {
            StmtKind::Def(def) => mutate_fn(def, target, counter, done),
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    mutate_nested_defs(body, target, counter, done);
                }
                if let Some(body) = else_ {
                    mutate_nested_defs(body, target, counter, done);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => mutate_nested_defs(body, target, counter, done),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    mutate_nested_defs(&mut arm.body, target, counter, done);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                mutate_nested_defs(body, target, counter, done);
                for arm in excepts {
                    mutate_nested_defs(&mut arm.body, target, counter, done);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => mutate_nested_defs(body, target, counter, done),
            _ => {}
        }
    }
}

/// The mutant operator for a given binary op (None = not mutated).
fn mutate_binop(op: BinOp) -> Option<BinOp> {
    use BinOp::*;
    Some(match op {
        Add => Sub,
        Sub => Add,
        Mul => Div,
        Div => Mul,
        FloorDiv => Div,
        Lt => GtEq,
        Gt => LtEq,
        LtEq => Gt,
        GtEq => Lt,
        Eq => NotEq,
        NotEq => Eq,
        And => Or,
        Or => And,
        _ => return None,
    })
}
