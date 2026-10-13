//! `sema repl` (LANGUAGE §5.48) — an interactive debug console, like `python
//! -i`: evaluate expressions/statements against a live interpreter, define
//! functions, inspect values, reflect interfaces (`:doc`), and pull the last
//! error's self-repair packet (`:trace`). Loads a project so all its functions
//! and types are in scope for interactive debugging.

use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::parser;

use crate::interp::{Ctx, Interp};
use crate::value::{FnVal, Value};

pub fn run_repl(root: Option<&Path>) -> Result<(), String> {
    // Load the given project (so its API is in scope); else a scratch project.
    let root_buf = match root {
        Some(r) if r.join("src").is_dir() => r.to_path_buf(),
        _ => {
            let tmp = std::env::temp_dir().join(format!("sema-repl-{}", std::process::id()));
            std::fs::create_dir_all(tmp.join("src")).map_err(|e| e.to_string())?;
            std::fs::write(
                tmp.join("src/main.sema"),
                "def __repl__() -> None !{}:\n    pass\n",
            )
            .map_err(|e| e.to_string())?;
            tmp
        }
    };
    let mut interp = Interp::load(&root_buf)?;

    let module = if interp.module_envs.contains_key("main") {
        "main".to_string()
    } else {
        interp
            .module_envs
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "main".to_string())
    };
    let base = interp.menv(&module);
    let ctx = Ctx {
        module: module.clone(),
        env: base.child(),
    };

    println!("sema repl — expressions print their value; `:help` for commands, Ctrl-D to exit.");
    let stdin = std::io::stdin();
    loop {
        print!("sema> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if stdin.read_line(&mut line).unwrap_or(0) == 0 {
            println!();
            break; // EOF
        }
        let mut src = line.trim_end().to_string();
        if src.trim().is_empty() {
            continue;
        }
        if let Some(rest) = src.trim().strip_prefix(':') {
            meta(&interp, rest.trim());
            continue;
        }
        // Block continuation: a line ending in `:` reads until a blank line.
        if src.trim_end().ends_with(':') {
            loop {
                print!(".... ");
                let _ = std::io::stdout().flush();
                let mut more = String::new();
                if stdin.read_line(&mut more).unwrap_or(0) == 0 || more.trim().is_empty() {
                    break;
                }
                src.push('\n');
                src.push_str(more.trim_end());
            }
        }
        eval_line(&mut interp, &ctx, &base, &src);
    }
    Ok(())
}

fn meta(interp: &Interp, cmd: &str) {
    let (head, arg) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
    match head {
        "help" | "" => {
            println!(":doc NAME   reflect a function's signature + docstring");
            println!(":trace      the last error's self-repair packet");
            println!(":q          quit");
        }
        "doc" => match interp.reflect(arg.trim()) {
            Some(s) => println!("{s}"),
            None => println!("no such function: {}", arg.trim()),
        },
        "trace" => {
            if let Value::Struct(t) = interp.build_trace() {
                if let Some(Value::Str(r)) = t.fields.borrow().get("report") {
                    print!("{r}");
                }
            }
        }
        "q" | "quit" | "exit" => std::process::exit(0),
        other => println!("unknown command :{other} (try :help)"),
    }
}

fn eval_line(interp: &mut Interp, ctx: &Ctx, base: &crate::env::Env, src: &str) {
    let module = match parser::parse(src) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("parse error: {}", e.message);
            return;
        }
    };
    // The same budget and clause passes as `sema check` and the loader
    // (D152): a snippet clause that nothing would read is rejected, not run.
    if let Err(error) = crate::clauses::validate_fragment(&module, src) {
        eprintln!("{error}");
        return;
    }
    for decl in &module.decls {
        match &decl.kind {
            // A bare expression prints its value.
            DeclKind::Stmt(Stmt {
                kind: StmtKind::Expr(e),
                ..
            }) => match interp.eval(ctx, e) {
                Ok(Value::None) => {}
                Ok(v) => println!("{}", v.display()),
                Err(f) => report_flow(interp, f),
            },
            // Other statements (assignments, control flow) execute in place.
            DeclKind::Stmt(stmt) => {
                if let Err(f) = interp.exec_stmt(ctx, stmt) {
                    report_flow(interp, f);
                }
            }
            // Interactive function definition: declare it in the module scope.
            DeclKind::Def(f) => {
                let fv = Value::Fn(Rc::new(FnVal {
                    def: Rc::new((**f).clone()),
                    module: ctx.module.clone(),
                    captured: None,
                    policies: Vec::new(),
                }));
                base.declare(&f.name, fv);
                println!("defined {}", f.name);
            }
            _ => eprintln!("(only expressions, statements, and `def` are supported at the REPL)"),
        }
    }
}

fn report_flow(interp: &mut Interp, flow: crate::errors::Flow) {
    if let crate::errors::Flow::Error(err) = flow {
        interp.capture_error(&err);
        eprintln!(
            "{}: {}  (:trace for the repair packet)",
            err.kind(),
            err.message()
        );
    }
}
