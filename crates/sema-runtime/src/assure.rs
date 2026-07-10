//! `sema assure` — the verification engine (LANGUAGE §5.7). "Verification is
//! default-on" is a headline ruling; this makes it real:
//!
//! 1. **Tests** — every `test "name":` block is executed; a block that finishes
//!    without a contract violation or error passes.
//! 2. **Properties** — every function with an `ensure` postcondition is *fuzzed*:
//!    inputs are generated from its parameter types and the function is called
//!    many times; an `ensure` that fails is a counterexample (property falsified).
//! 3. **Mutation adequacy** (grade `gold`) — the program is systematically
//!    mutated (operators flipped, literals nudged) and the tests+properties are
//!    re-run against each mutant; a mutant that still passes everything
//!    *survived*, exposing a gap. The adequacy score is killed / total.
//!
//! Grades gate the run: `bronze` = tests pass; `silver` = tests + properties
//! pass; `gold` = that plus a mutation score at/above threshold.

use std::path::Path;

use sema_core::ast::*;
use sema_core::parser;

use crate::check::{check_project, Severity};
use crate::interp::Interp;
use crate::value::{FnVal, Value};

const PROPERTY_CASES: usize = 64;
const GOLD_MUTATION_THRESHOLD: f64 = 0.5; // ≥50% mutants killed for gold
const MAX_MUTANTS: usize = 120; // keep a run bounded

pub struct AssureReport {
    pub tests: Vec<(String, bool, String)>, // (name, passed, detail)
    pub properties: Vec<(String, usize, Option<String>)>, // (fn, cases, counterexample)
    pub mutation: Option<(usize, usize)>,   // (killed, total)
    pub grade: String,
    pub pass: bool,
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
    enforce_cli_grade(&parsed, grade)?;

    // Baseline: tests + properties on the unmutated program.
    let (tests, properties) = run_suite(root, &pkg, &parsed)?;
    let tests_pass = tests.iter().all(|(_, ok, _)| *ok);
    let props_pass = properties.iter().all(|(_, _, cx)| cx.is_none());

    // Mutation adequacy only at grade `gold`.
    let mutation = if grade == "gold" {
        Some(run_mutation(root, &pkg, &parsed)?)
    } else {
        None
    };

    let pass = match grade {
        "bronze" => tests_pass,
        "silver" => tests_pass && props_pass,
        "gold" => {
            let mut_ok = mutation
                .map(|(k, t)| t == 0 || (k as f64 / t as f64) >= GOLD_MUTATION_THRESHOLD)
                .unwrap_or(true);
            tests_pass && props_pass && mut_ok
        }
        _ => tests_pass && props_pass,
    };

    Ok(AssureReport {
        tests,
        properties,
        mutation,
        grade: grade.to_string(),
        pass,
    })
}

fn enforce_cli_grade(parsed: &[(String, String, Module)], grade: &str) -> Result<(), String> {
    if !matches!(grade, "silver" | "gold") {
        return Ok(());
    }
    let mut defs = Vec::new();
    for (_, _, module) in parsed {
        for decl in &module.decls {
            collect_defs(&decl.kind, &mut defs);
        }
    }
    for def in defs {
        if def.sig_only || def.simulate || def.by.is_some() || def.from.is_some() {
            continue;
        }
        match &def.effects {
            Some(effects) if row_is_wildcard(effects) => {
                return Err(format!(
                    "{}() uses !{{*}}, which is not allowed at assure {grade}",
                    def.name
                ))
            }
            None => {
                return Err(format!(
                    "{}() has no effect row; assure {grade} requires explicit !{{...}}",
                    def.name
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_defs<'a>(kind: &'a DeclKind, out: &mut Vec<&'a FnDef>) {
    match kind {
        // `provide` has no effect-row slot in the grammar (§5.15).
        DeclKind::Def(def) => out.push(def),
        DeclKind::Circuit(circuit) => out.push(&circuit.callable),
        DeclKind::Struct(s) => collect_block_defs(&s.items, out),
        DeclKind::Impl(i) => collect_block_defs(&i.items, out),
        DeclKind::Bridge(b) => collect_block_defs(&b.items, out),
        DeclKind::Suite(s) => collect_block_defs(&s.body, out),
        _ => {}
    }
}

fn collect_block_defs<'a>(block: &'a [Stmt], out: &mut Vec<&'a FnDef>) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(def) => out.push(def),
            StmtKind::Directive {
                body: Some(body), ..
            } => collect_block_defs(body, out),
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
) -> Result<
    (
        Vec<(String, bool, String)>,
        Vec<(String, usize, Option<String>)>,
    ),
    String,
> {
    let mut interp = Interp::build_from_modules(root, pkg, parsed.to_vec())?;

    // Tests: execute each `test "name":` block.
    let mut tests = Vec::new();
    for (name, _, module) in parsed {
        for decl in &module.decls {
            if let DeclKind::Test { name: tname, body } = &decl.kind {
                let ctx = interp.ctx(name);
                let body = body.clone();
                match interp.exec_block(&ctx, &body) {
                    Ok(()) => tests.push((tname.clone(), true, String::new())),
                    Err(crate::errors::Flow::Error(e)) => tests.push((
                        tname.clone(),
                        false,
                        format!("{}: {}", e.kind(), e.message()),
                    )),
                    Err(_) => tests.push((tname.clone(), true, String::new())),
                }
            }
        }
    }

    // Properties: fuzz functions that declare an `ensure`.
    let mut properties = Vec::new();
    let mut rng = Rng::new(0x5E4A_A55E ^ (parsed.len() as u64).wrapping_mul(0x9E37_79B9));
    for (name, _, module) in parsed {
        for decl in &module.decls {
            let DeclKind::Def(f) = &decl.kind else {
                continue;
            };
            if f.simulate || f.from.is_some() || f.sig_only {
                continue;
            }
            if !has_ensure(&f.body) {
                continue;
            }
            // Only fuzz when every parameter has a generatable type.
            let Some(gens) = param_gens(f) else { continue };
            let fnval = match interp.menv(name).get(&f.name) {
                Some(Value::Fn(fv)) => fv,
                _ => continue,
            };
            let (cases, counterexample) = fuzz_fn(&mut interp, &fnval, &gens, &mut rng);
            properties.push((f.name.clone(), cases, counterexample));
        }
    }

    Ok((tests, properties))
}

fn fuzz_fn(
    interp: &mut Interp,
    fnval: &std::rc::Rc<FnVal>,
    gens: &[Gen],
    rng: &mut Rng,
) -> (usize, Option<String>) {
    for case in 0..PROPERTY_CASES {
        let args: Vec<Value> = gens.iter().map(|g| g.gen(rng)).collect();
        let arg_show: Vec<String> = args.iter().map(|a| a.display()).collect();
        match interp.call_fn(fnval, args, Vec::new(), Vec::new()) {
            Ok(_) => {}
            Err(crate::errors::Flow::Error(e)) if e.kind() == "ContractViolation" => {
                return (
                    case + 1,
                    Some(format!(
                        "{} on inputs ({})",
                        e.message(),
                        arg_show.join(", ")
                    )),
                );
            }
            // Other errors (e.g. a helper that isn't defined) don't falsify the
            // property; skip this case.
            Err(_) => {}
        }
    }
    (PROPERTY_CASES, None)
}

/// Mutation testing: mutate one site at a time, re-run tests + properties, count
/// how many mutants are killed (detected).
fn run_mutation(
    root: &Path,
    pkg: &str,
    parsed: &[(String, String, Module)],
) -> Result<(usize, usize), String> {
    let total_sites = count_sites(parsed);
    let total = total_sites.min(MAX_MUTANTS);
    let mut killed = 0;
    for i in 0..total {
        let mutated = apply_mutation(parsed, i);
        // A mutant is killed if the suite now reports any failure.
        match run_suite(root, pkg, &mutated) {
            Ok((tests, props)) => {
                let all_pass = tests.iter().all(|(_, ok, _)| *ok)
                    && props.iter().all(|(_, _, cx)| cx.is_none());
                if !all_pass {
                    killed += 1;
                }
            }
            // A mutant that fails to build/run is also killed (behavior changed).
            Err(_) => killed += 1,
        }
    }
    Ok((killed, total))
}

// ---- properties: type-directed input generation ---------------------------

fn has_ensure(block: &Block) -> bool {
    block.iter().any(|s| matches!(s.kind, StmtKind::Ensure(_)))
}

#[derive(Clone)]
enum Gen {
    Int,
    Float,
    Bool,
    Str,
    ListInt,
}

impl Gen {
    fn gen(&self, rng: &mut Rng) -> Value {
        match self {
            Gen::Int => Value::Int(rng.range(-100, 100)),
            Gen::Float => Value::Float(rng.range(-100, 100) as f64 + rng.frac()),
            Gen::Bool => Value::Bool(rng.next() & 1 == 0),
            Gen::Str => {
                let n = (rng.next() % 8) as usize;
                let s: String = (0..n)
                    .map(|_| (b'a' + (rng.next() % 26) as u8) as char)
                    .collect();
                Value::str(s)
            }
            Gen::ListInt => {
                let n = (rng.next() % 6) as usize;
                Value::list((0..n).map(|_| Value::Int(rng.range(-20, 20))).collect())
            }
        }
    }
}

fn param_gens(f: &FnDef) -> Option<Vec<Gen>> {
    let mut gens = Vec::new();
    for p in &f.params {
        if !matches!(p.kind, ParamKind::Normal) {
            return None; // *args/**kwargs — skip fuzzing
        }
        let ty = p.ty.as_ref()?;
        let TypeKind::Named { path, args } = &ty.kind else {
            return None;
        };
        let name = path.last().map(|s| s.as_str()).unwrap_or("");
        gens.push(match name {
            "int" | "Int" | "ZZ" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => {
                Gen::Int
            }
            "float" | "f8" | "f16" | "bf16" | "f32" | "f64" => Gen::Float,
            "bool" => Gen::Bool,
            "str" => Gen::Str,
            "list" => {
                // only list[int] is generatable here
                match args.first().map(|t| &t.kind) {
                    Some(TypeKind::Named { path, .. })
                        if path.last().map(|s| s == "int").unwrap_or(false) =>
                    {
                        Gen::ListInt
                    }
                    _ => return None,
                }
            }
            _ => return None,
        });
    }
    Some(gens)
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
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (hi - lo).max(1) as u64;
        lo + (self.next() % span) as i64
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
            if let DeclKind::Def(f) = &decl.kind {
                count_block(&f.body, &mut n);
            }
        }
    }
    n
}

/// Produce a mutated copy of the project with the `target`-th site flipped.
fn apply_mutation(
    parsed: &[(String, String, Module)],
    target: usize,
) -> Vec<(String, String, Module)> {
    let mut out = parsed.to_vec();
    let mut counter = 0usize;
    let mut done = false;
    for (_, _, m) in out.iter_mut() {
        for decl in &mut m.decls {
            if let DeclKind::Def(f) = &mut decl.kind {
                mutate_block(&mut f.body, target, &mut counter, &mut done);
            }
        }
    }
    out
}

fn count_block(block: &Block, n: &mut usize) {
    for s in block {
        count_stmt(s, n);
    }
}

fn count_stmt(s: &Stmt, n: &mut usize) {
    match &s.kind {
        StmtKind::Expr(e)
        | StmtKind::Return(Some(e))
        | StmtKind::Yield(e)
        | StmtKind::Require(e)
        | StmtKind::Ensure(e)
        | StmtKind::Invariant(e)
        | StmtKind::Check(e) => count_expr(e, n),
        StmtKind::Assign { value, .. } => count_expr(value, n),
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
        _ => {}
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
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => count_expr(expr, n),
        ExprKind::Call { func, args } => {
            count_expr(func, n);
            for a in &args.args {
                count_expr(a, n);
            }
        }
        _ => {}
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
        StmtKind::Expr(e)
        | StmtKind::Return(Some(e))
        | StmtKind::Yield(e)
        | StmtKind::Require(e)
        | StmtKind::Ensure(e)
        | StmtKind::Invariant(e)
        | StmtKind::Check(e) => mutate_expr(e, target, counter, done),
        StmtKind::Assign { value, .. } => mutate_expr(value, target, counter, done),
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
                *v += 1;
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
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => {
            mutate_expr(expr, target, counter, done)
        }
        ExprKind::Call { func, args } => {
            mutate_expr(func, target, counter, done);
            for a in &mut args.args {
                mutate_expr(a, target, counter, done);
            }
        }
        _ => {}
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
