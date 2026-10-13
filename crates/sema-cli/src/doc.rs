//! `sema doc` — documentation as a first-class, reflected artifact (LANGUAGE
//! §5.47). Merges authored **docstrings** (a triple-quoted string as the first
//! statement of a module / def / struct / enum) with **reflection** over the AST
//! (names, typed params, return types, effect rows, decorators, struct fields,
//! enum variants) into clean Markdown — signature code blocks + the prose, with
//! LaTeX (`$...$`/`$$...$$`), GitHub admonitions (`> [!NOTE]`), and `sema` code
//! examples flowing straight through.
//!
//! Usage: sema doc <project> [--out DIR] [--skills] [--html]
//!   --skills  emit each module's doc with skill frontmatter, so docs load as
//!             model context via `skills.load` (§5.39) — code that documents
//!             itself to both humans and models.
//!   --html    also render bounded self-contained HTML with inert inline CSS.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use sema_core::ast::*;
use sema_core::parser;

pub fn cmd_doc(args: &[String]) -> ExitCode {
    let embedded = args.iter().any(|a| a == "--stdlib");
    let project = match args.first().filter(|a| !a.starts_with("--")) {
        Some(p) => PathBuf::from(p),
        None if embedded => PathBuf::from("."),
        None => {
            eprintln!("usage: sema doc <project>|--stdlib [--out DIR] [--skills] [--html]");
            return ExitCode::from(2);
        }
    };
    let skills = args.iter().any(|a| a == "--skills");
    let html = args.iter().any(|a| a == "--html");
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| project.join("docs/api"));

    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("sema doc: {e}");
        return ExitCode::FAILURE;
    }
    let mut modules: Vec<(String, String)> = if embedded {
        sema_runtime::loader::embedded_sources()
            .map(|(name, source)| (name.into(), source.into()))
            .collect()
    } else {
        let src_dir = if project.join("src").is_dir() {
            project.join("src")
        } else {
            project.clone()
        };
        let entries = match std::fs::read_dir(&src_dir) {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!("sema doc: cannot read {}: {error}", src_dir.display());
                return ExitCode::FAILURE;
            }
        };
        let mut modules = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "sema") {
                match std::fs::read_to_string(&path) {
                    Ok(source) => modules.push((
                        path.file_stem().unwrap().to_string_lossy().into_owned(),
                        source,
                    )),
                    Err(error) => {
                        eprintln!("sema doc: {}: {error}", path.display());
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
        modules
    };
    modules.sort_by(|a, b| a.0.cmp(&b.0));

    let mut index = String::from("# API documentation\n\n");
    let mut count = 0;
    for (name, src) in &modules {
        let module = match parser::parse(&src) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("sema doc: {name}: parse error: {}", e.message);
                continue;
            }
        };
        let mut md = render_module(name, src, &module, skills);
        if embedded {
            md.push_str(&render_embedded_exports(name, &module));
        }
        let md_path = out.join(format!("{name}.md"));
        if std::fs::write(&md_path, &md).is_ok() {
            index.push_str(&format!("- [{name}]({name}.md)\n"));
            count += 1;
            if html {
                let _ = std::fs::write(out.join(format!("{name}.html")), render_html(name, &md));
            }
        }
    }
    // Native modules (§5.32; release contract §W3): reflected from the same
    // signature registry the checker and LSP consume, so `sema doc` documents
    // the native surface a project can actually call.
    index.push_str("\n## Native modules\n\n");
    for (stem, title, markdown) in render_native_pages() {
        let md_path = out.join(format!("{stem}.md"));
        if std::fs::write(&md_path, &markdown).is_ok() {
            index.push_str(&format!("- [{title}]({stem}.md)\n"));
            count += 1;
            if html {
                let _ = std::fs::write(
                    out.join(format!("{stem}.html")),
                    render_html(&title, &markdown),
                );
            }
        }
    }
    let manifest_name = "native-signatures.json";
    match render_native_manifest() {
        Ok(manifest) => {
            if let Err(error) = std::fs::write(out.join(manifest_name), manifest) {
                eprintln!("sema doc: cannot write {manifest_name}: {error}");
                return ExitCode::FAILURE;
            }
            index.push_str(&format!(
                "- [machine-readable signatures]({manifest_name})\n"
            ));
        }
        Err(error) => {
            eprintln!("sema doc: cannot encode native signatures: {error}");
            return ExitCode::FAILURE;
        }
    }
    let _ = std::fs::write(out.join("index.md"), index);
    println!("[sema] documented {count} module(s) → {}", out.display());
    ExitCode::SUCCESS
}

// ---- docstring extraction -------------------------------------------------

/// A statement that is a bare string literal (a docstring) → its cleaned text.
fn str_stmt(stmt: &Stmt) -> Option<String> {
    if let StmtKind::Expr(e) = &stmt.kind {
        if let ExprKind::Lit(Lit::Str(s)) = &e.kind {
            return Some(clean_doc(s));
        }
    }
    None
}

/// The docstring of a body block = its first statement, if a bare string.
fn docstring(block: &Block) -> Option<String> {
    block.first().and_then(str_stmt)
}

/// The module docstring = the first top-level statement, if a bare string.
fn module_doc(module: &Module) -> Option<String> {
    match module.decls.first() {
        Some(Decl {
            kind: DeclKind::Stmt(s),
            ..
        }) => str_stmt(s),
        _ => None,
    }
}

/// Dedent + trim a (possibly multi-line, indented) docstring, like Python's
/// `inspect.cleandoc`: trim the first line, remove the common leading whitespace
/// from the rest, and drop leading/trailing blank lines.
fn clean_doc(s: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let indent = lines
        .iter()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i == 0 {
            out.push(l.trim().to_string());
        } else {
            out.push(
                l.get(indent..)
                    .unwrap_or_else(|| l.trim_start())
                    .trim_end()
                    .to_string(),
            );
        }
    }
    while out.first().map_or(false, |l| l.is_empty()) {
        out.remove(0);
    }
    while out.last().map_or(false, |l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

// ---- reflection + markdown ------------------------------------------------

fn render_module(name: &str, src: &str, module: &Module, skills: bool) -> String {
    let total_ok = module_totality_ok(name, module);
    let mut out = String::new();
    let mdoc = module_doc(module).unwrap_or_default();

    if skills {
        let desc = mdoc
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        out.push_str(&format!("---\nname: {name}\ndescription: {desc}\n---\n\n"));
    }
    out.push_str(&format!("# `{name}`\n\n"));
    if !mdoc.trim().is_empty() {
        out.push_str(mdoc.trim());
        out.push_str("\n\n");
    }

    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(f) => out.push_str(&render_fn(
                f,
                docstring(&f.body).as_deref().unwrap_or(""),
                total_ok,
            )),
            DeclKind::Agent(a) => out.push_str(&render_callable(
                "agent",
                &a.callable,
                docstring(&a.callable.body).as_deref().unwrap_or(""),
                total_ok,
            )),
            DeclKind::Circuit(c) => out.push_str(&render_callable(
                "circuit",
                &c.callable,
                docstring(&c.callable.body).as_deref().unwrap_or(""),
                total_ok,
            )),
            DeclKind::Struct(s) => out.push_str(&render_struct(
                s,
                docstring(&s.items).as_deref().unwrap_or(""),
            )),
            DeclKind::Enum(e) => out.push_str(&render_enum(
                e,
                docstring(&e.items).as_deref().unwrap_or(""),
            )),
            DeclKind::Trait(t) => out.push_str(&render_suite(
                "trait",
                &t.name,
                docstring(&t.body).as_deref().unwrap_or(""),
            )),
            DeclKind::Bridge(b) => out.push_str(&render_suite("bridge", &b.name, "")),
            DeclKind::Stmt(stmt) if decl.pub_binding => {
                if let Some(binding) = render_pub_binding(src, decl.span, stmt) {
                    out.push_str(&binding);
                }
            }
            _ => {}
        }
    }
    out
}

/// `pub NAME = expr` (§5.18): the exported binding as written, documented by
/// the `#` comment block directly above it.
fn render_pub_binding(src: &str, span: sema_core::span::Span, stmt: &Stmt) -> Option<String> {
    let StmtKind::Assign {
        target: AssignTarget::Name(name),
        ..
    } = &stmt.kind
    else {
        return None;
    };
    let start = usize::try_from(span.start).ok()?.min(src.len());
    let end = usize::try_from(span.end).ok()?.min(src.len());
    let line_start = src.get(..start)?.rfind('\n').map_or(0, |index| index + 1);
    let text = src.get(line_start..end)?.trim();
    let mut comments: Vec<&str> = src
        .get(..line_start)?
        .lines()
        .rev()
        .map(str::trim)
        .take_while(|line| line.starts_with('#'))
        .map(|line| line.trim_start_matches('#').trim())
        .collect();
    comments.reverse();
    let mut s = format!("## `pub {name}`\n\n```sema\n{text}\n```\n\n");
    let doc = comments.join("\n");
    if !doc.is_empty() {
        s.push_str(&doc);
        s.push_str("\n\n");
    }
    Some(s)
}

fn render_fn(f: &FnDef, doc: &str, total_ok: bool) -> String {
    render_callable("def", f, doc, total_ok)
}

/// Module-level totality verdict: true when every `ensure total` claim in
/// the module verifies. Rendered per-def, computed once per module.
fn module_totality_ok(name: &str, module: &Module) -> bool {
    let mut diags = Vec::new();
    sema_runtime::totality::verify_module(name, "", module, &mut diags);
    diags.is_empty()
}

fn render_callable(kind: &str, f: &FnDef, doc: &str, total_ok: bool) -> String {
    let mut s = format!("## `{kind} {}`\n\n", f.name);
    s.push_str("```sema\n");
    s.push_str(&signature_as(kind, f));
    s.push_str("\n```\n\n");
    if !f.params.is_empty() {
        s.push_str("**Parameters**\n\n| name | type |\n|---|---|\n");
        for p in &f.params {
            if p.name == "self" {
                continue;
            }
            s.push_str(&format!(
                "| `{}` | `{}` |\n",
                p.name,
                p.ty.as_ref()
                    .map(render_type)
                    .unwrap_or_else(|| "any".into())
            ));
        }
        s.push('\n');
    }
    if let Some(ret) = &f.ret {
        s.push_str(&format!("**Returns** `{}`\n\n", render_type(ret)));
    }
    if let Some(effs) = render_effects(&f.effects) {
        s.push_str(&format!("**Effects** `{effs}`\n\n"));
    }
    if sema_runtime::totality::claims_total(f) {
        // Never render intent as proof: the badge re-runs the verifier at
        // generation time (§3.6).
        if total_ok {
            s.push_str("**Total** verified — terminates and yields a value on every input satisfying its `require` domain (§3.6)\n\n");
        } else {
            s.push_str("**Total** claimed — but verification FAILS under `sema check`; fix the diagnostics before trusting this signature (§3.6)\n\n");
        }
    }
    if !doc.trim().is_empty() {
        s.push_str(doc.trim());
        s.push_str("\n\n");
    }
    s
}

fn render_struct(st: &StructDecl, doc: &str) -> String {
    let mut s = format!("## `struct {}`\n\n", st.name);
    if !doc.trim().is_empty() {
        s.push_str(doc.trim());
        s.push_str("\n\n");
    }
    if !st.fields.is_empty() {
        s.push_str("**Fields**\n\n| field | type | descriptor |\n|---|---|---|\n");
        for fld in &st.fields {
            let d = fld.sem.clone().unwrap_or_default();
            s.push_str(&format!(
                "| `{}` | `{}` | {} |\n",
                fld.name,
                render_type(&fld.ty),
                d
            ));
        }
        s.push('\n');
    }
    s
}

fn render_enum(e: &EnumDecl, doc: &str) -> String {
    let mut s = format!("## `enum {}`\n\n", e.name);
    if !doc.trim().is_empty() {
        s.push_str(doc.trim());
        s.push_str("\n\n");
    }
    if !e.variants.is_empty() {
        s.push_str("**Variants**\n\n");
        for v in &e.variants {
            let params: Vec<String> = v
                .params
                .iter()
                .map(|p| {
                    p.ty.as_ref()
                        .map(render_type)
                        .unwrap_or_else(|| "any".into())
                })
                .collect();
            if params.is_empty() {
                s.push_str(&format!("- `{}`\n", v.name));
            } else {
                s.push_str(&format!("- `{}({})`\n", v.name, params.join(", ")));
            }
        }
        s.push('\n');
    }
    s
}

fn render_suite(kind: &str, name: &str, doc: &str) -> String {
    let mut s = format!("## `{kind} {name}`\n\n");
    if !doc.trim().is_empty() {
        s.push_str(doc.trim());
        s.push_str("\n\n");
    }
    s
}

fn signature_as(kind: &str, f: &FnDef) -> String {
    let mut s = String::new();
    if f.simulate {
        s.push_str("simulate ");
    }
    if f.stream {
        s.push_str("stream ");
    }
    s.push_str(kind);
    s.push(' ');
    s.push_str(&f.name);
    if !f.type_params.is_empty() {
        let tps: Vec<String> = f.type_params.iter().map(|t| t.render()).collect();
        s.push_str(&format!("[{}]", tps.join(", ")));
    }
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| {
            let prefix = match p.kind {
                ParamKind::VarArgs => "*",
                ParamKind::KwArgs => "**",
                ParamKind::Normal => "",
            };
            match &p.ty {
                Some(t) => format!("{prefix}{}: {}", p.name, render_type(t)),
                None => format!("{prefix}{}", p.name),
            }
        })
        .collect();
    s.push_str(&format!("({})", params.join(", ")));
    if let Some(ret) = &f.ret {
        s.push_str(&format!(" -> {}", render_type(ret)));
    }
    if let Some(effs) = render_effects(&f.effects) {
        s.push_str(&format!(" {effs}"));
    }
    s
}

fn render_type(t: &Type) -> String {
    match &t.kind {
        TypeKind::Named { path, args } => {
            let base = path.join(".");
            if args.is_empty() {
                base
            } else {
                format!(
                    "{base}[{}]",
                    args.iter().map(render_type).collect::<Vec<_>>().join(", ")
                )
            }
        }
        TypeKind::Union(items) => items
            .iter()
            .map(render_type)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeKind::Tuple(ts) => format!(
            "({})",
            ts.iter().map(render_type).collect::<Vec<_>>().join(", ")
        ),
        TypeKind::Fn {
            params,
            ret,
            effects,
        } => {
            let ps = params
                .iter()
                .map(render_type)
                .collect::<Vec<_>>()
                .join(", ");
            let e = render_effects(effects)
                .map(|row| format!(" {row}"))
                .unwrap_or_default();
            format!("({ps}) -> {}{e}", render_type(ret))
        }
        TypeKind::None => "None".to_string(),
    }
}

/// The row exactly as it is written — `!{a, b}`, the pure `!{}`, or `!{*}`.
/// `None` for an omitted row: there is nothing declared to document, which is
/// what the old `Option<Vec<Effect>>` guard expressed.
fn render_effects(row: &EffectRow) -> Option<String> {
    match row {
        EffectRow::Inferred => None,
        EffectRow::Declared(effs) => {
            let items: Vec<String> = effs.iter().map(|e| e.path.join(".")).collect();
            Some(format!("!{{{}}}", items.join(", ")))
        }
        EffectRow::Wildcard(_) => Some("!{*}".to_string()),
    }
}

/// Only the explicit `--stdlib` path uses this combined imported surface.
/// Ordinary projects named json/toml/etc. keep their own declared APIs.
fn render_embedded_exports(stem: &str, module: &Module) -> String {
    let exports = sema_runtime::check::embedded_native_exports(stem, module);
    if exports.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## Supplemental native exports\n\nThese implemented members are importable alongside the source declarations above. Source wrappers retain their own signatures and keyword rules.\n\n");
    for row in exports.values() {
        out.push_str(&format!("### `{}`\n\n{}\n\n", row.signature(), row.doc));
        out.push_str(&format!("- positional arity: {}..{}\n- keywords: {:?}\n- returns: `{}`\n- effects: `{}`\n- availability: Runtime\n\n",
            row.arity.min, row.arity.max.map(|n| n.to_string()).unwrap_or_else(|| "unbounded".into()), row.keywords,
            row.returns.display(), if row.effects.is_empty() { "pure".into() } else { row.effects.join(", ") }));
    }
    out
}

// ---- native-module reflection (registry-driven) -----------------------------

/// One documentation page per native namespace, rendered from the signature
/// registry (`sema_runtime::native_registry`) — the authoritative table also
/// consumed by `sema check` and the LSP. Returns (file stem, title, markdown).
fn render_native_pages() -> Vec<(String, String, String)> {
    use sema_runtime::native_registry::{self, NativeModule};
    native_registry::modules().map(|module| {
        let (title, intro) = match module {
            NativeModule::Math => ("math (native)".to_string(), "Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32)."),
            NativeModule::Lean => ("lean (native adapter)".to_string(), "Bounded Lean 4.10.0 kernel adapter; calls require `proc.run` (LANGUAGE D109)."),
            NativeModule::Smt => ("smt (native adapter)".to_string(), "Governed bounded QF_LIA/QF_LRA decision adapter; external unsat remains unverified."),
            NativeModule::Cas => ("cas (native adapter)".to_string(), "Pinned CPython 3.12.12 / SymPy 1.14.0 symbolic producer — bring it in with `import cas`; calls require `proc.run` and use a safe non-evaluating expression grammar. External CAS output is unverified immutable evidence."),
            NativeModule::Latex => ("latex (native)".to_string(), "Bounded console LaTeX math rendering via the pinned txm layout engine."),
            NativeModule::Python => ("python (native adapter)".to_string(), "Governed persistent Python worker; foreign callable keyword forwarding is explicit."),
            NativeModule::Builtin => ("native builtins".to_string(), "Ambient native constructors, collections, casts, tensors and provider calls — no import required."),
            NativeModule::Equation => ("equation operators".to_string(), "Operators available inside `equation:` blocks — not ordinary runtime members."),
            NativeModule::Namespace(_) => (format!("{} (native namespace)", module.label()), "Native namespace calls validate arguments before effects or provider invocation. Options documented as dictionaries are positional, not keyword forwarding."),
            NativeModule::Receiver(_) => (format!("{} (native receiver)", module.label()), "Receiver methods validate the arguments after the implicit receiver, including stored bound-method aliases."),
        };
        let label = module.label().to_lowercase().replace('.', "-");
        let stem = if matches!(module, NativeModule::Receiver(_)) { format!("native-receiver-{label}") } else { format!("native-{label}") };
        let page = render_native_page(module, &title, intro);
        (stem, title, page)
    }).collect()
}
fn render_native_manifest() -> Result<String, String> {
    use sema_runtime::native_registry::{
        self, Availability, CallbackParameter, KeywordPolicy, MemberKind,
    };
    let signatures = native_registry::all()
        .map(|signature| {
            let (keyword_policy, keyword_names) = match signature.keywords {
                KeywordPolicy::Rejected => ("rejected", Vec::new()),
                KeywordPolicy::Only(names) | KeywordPolicy::Bound { allowed: names, .. } => {
                    ("only", names.to_vec())
                }
                KeywordPolicy::Physics { .. } => (
                    "only",
                    signature
                        .keyword_names()
                        .expect("physics keywords")
                        .to_vec(),
                ),
                KeywordPolicy::Any => ("any", Vec::new()),
            };
            let (required, bindings) = match signature.keywords {
                KeywordPolicy::Bound { required, .. } | KeywordPolicy::Physics { required, .. } => {
                    (required, true)
                }
                KeywordPolicy::Only(_) => (&[][..], true),
                _ => (&[][..], false),
            };
            let slots = if bindings {
                keyword_names
                    .iter()
                    .filter_map(|keyword| {
                        signature.keyword_slot(keyword).map(|slot| {
                            sema_runtime::Value::dict(BTreeMap::from([
                                ("name".into(), sema_runtime::Value::str(*keyword)),
                                ("slot".into(), sema_runtime::Value::Int(slot as i64)),
                            ]))
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let params = signature
                .params
                .iter()
                .map(|(name, domain)| {
                    sema_runtime::Value::dict(BTreeMap::from([
                        ("name".into(), sema_runtime::Value::str(*name)),
                        ("domain".into(), sema_runtime::Value::str(domain.label())),
                    ]))
                })
                .collect();
            let callback = match signature.callback_parameter() {
                Some(CallbackParameter::Positional(index)) => {
                    sema_runtime::Value::dict(BTreeMap::from([
                        ("kind".into(), sema_runtime::Value::str("positional")),
                        ("index".into(), sema_runtime::Value::Int(index as i64)),
                        (
                            "name".into(),
                            sema_runtime::Value::str(signature.params[index].0),
                        ),
                    ]))
                }
                Some(CallbackParameter::Keyword(name)) => {
                    sema_runtime::Value::dict(BTreeMap::from([
                        ("kind".into(), sema_runtime::Value::str("keyword")),
                        ("name".into(), sema_runtime::Value::str(name)),
                    ]))
                }
                None => sema_runtime::Value::None,
            };
            sema_runtime::Value::dict(BTreeMap::from([
                (
                    "qualified_name".into(),
                    sema_runtime::Value::str(signature.qualified_name()),
                ),
                (
                    "module".into(),
                    sema_runtime::Value::str(signature.module.label()),
                ),
                ("name".into(), sema_runtime::Value::str(signature.name)),
                (
                    "kind".into(),
                    sema_runtime::Value::str(match signature.kind {
                        MemberKind::Function => "function",
                        MemberKind::Constant => "constant",
                    }),
                ),
                (
                    "availability".into(),
                    sema_runtime::Value::str(match signature.availability {
                        Availability::Runtime => "runtime",
                        Availability::EquationOnly => "equation-only",
                    }),
                ),
                ("family".into(), sema_runtime::Value::str(signature.family)),
                (
                    "arity_min".into(),
                    sema_runtime::Value::Int(signature.arity.min as i64),
                ),
                (
                    "arity_max".into(),
                    signature
                        .arity
                        .max
                        .map(|value| sema_runtime::Value::Int(value as i64))
                        .unwrap_or(sema_runtime::Value::None),
                ),
                ("params".into(), sema_runtime::Value::list(params)),
                ("callback_parameter".into(), callback),
                ("unique_keywords".into(), sema_runtime::Value::Bool(true)),
                (
                    "required_keywords".into(),
                    sema_runtime::Value::list(
                        required
                            .iter()
                            .map(|name| sema_runtime::Value::str(*name))
                            .collect(),
                    ),
                ),
                ("keyword_slots".into(), sema_runtime::Value::list(slots)),
                (
                    "keyword_policy".into(),
                    sema_runtime::Value::str(keyword_policy),
                ),
                (
                    "keyword_names".into(),
                    sema_runtime::Value::list(
                        keyword_names
                            .into_iter()
                            .map(sema_runtime::Value::str)
                            .collect(),
                    ),
                ),
                ("domain".into(), sema_runtime::Value::str(signature.domain)),
                (
                    "returns".into(),
                    sema_runtime::Value::str(signature.returns.display()),
                ),
                (
                    "shape".into(),
                    sema_runtime::Value::str(signature.shape.label()),
                ),
                (
                    "effects".into(),
                    sema_runtime::Value::list(
                        signature
                            .effects
                            .iter()
                            .map(|effect| sema_runtime::Value::str(*effect))
                            .collect(),
                    ),
                ),
                (
                    "signature".into(),
                    sema_runtime::Value::str(signature.signature()),
                ),
                (
                    "example".into(),
                    sema_runtime::Value::str(signature.example),
                ),
                ("doc".into(), sema_runtime::Value::str(signature.doc)),
            ]))
        })
        .collect();
    let manifest = sema_runtime::Value::dict(BTreeMap::from([
        (
            "schema".into(),
            sema_runtime::Value::str("sema.native-signatures/v2"),
        ),
        (
            "row_count".into(),
            sema_runtime::Value::Int(native_registry::all().count() as i64),
        ),
        ("signatures".into(), sema_runtime::Value::list(signatures)),
    ]));
    sema_runtime::encode_json(&manifest)
        .map(|mut json| {
            json.push('\n');
            json
        })
        .map_err(|error| error.to_string())
}

fn render_native_page(
    module: sema_runtime::native_registry::NativeModule,
    title: &str,
    intro: &str,
) -> String {
    use sema_runtime::native_registry::{self, CallbackParameter, KeywordPolicy};
    let mut out = format!("# {title}\n\n{intro}\n\n");
    // Family sections in table order (first occurrence wins).
    let mut families: Vec<&'static str> = Vec::new();
    for signature in native_registry::members(module) {
        if !families.contains(&signature.family) {
            families.push(signature.family);
        }
    }
    for family in families {
        out.push_str(&format!("## {family}\n\n"));
        for signature in
            native_registry::members(module).filter(|signature| signature.family == family)
        {
            out.push_str(&format!("### `{}`\n\n", signature.signature()));
            out.push_str(signature.doc);
            out.push_str("\n\n");
            out.push_str(&format!("- domain: {}\n", signature.domain));
            out.push_str(&format!("- shape: {}\n", signature.shape.label()));
            out.push_str(&format!("- returns: `{}`\n", signature.returns.display()));
            match signature.keywords {
                KeywordPolicy::Rejected => {}
                KeywordPolicy::Only(allowed) | KeywordPolicy::Bound { allowed, .. } => {
                    out.push_str(&format!("- keywords: `{}`\n", allowed.join("`, `")));
                }
                KeywordPolicy::Physics { .. } => {
                    out.push_str(&format!(
                        "- keywords: `{}`\n",
                        signature
                            .keyword_names()
                            .expect("physics keywords")
                            .join("`, `")
                    ));
                }
                KeywordPolicy::Any => out.push_str("- keywords: any unique names\n"),
            }
            if let KeywordPolicy::Bound { required, .. } | KeywordPolicy::Physics { required, .. } =
                signature.keywords
            {
                if !required.is_empty() {
                    out.push_str(&format!(
                        "- required keywords: `{}`\n",
                        required.join("`, `")
                    ));
                }
            }
            out.push_str("- duplicate keywords and positional/keyword rebinding: rejected\n");
            match signature.callback_parameter() {
                Some(CallbackParameter::Positional(index)) => out.push_str(&format!(
                    "- executed callback: `{}` (positional index {index}, zero-based); its effects are required in addition to the native effects\n",
                    signature.params[index].0
                )),
                Some(CallbackParameter::Keyword(name)) => out.push_str(&format!(
                    "- executed callback: keyword `{name}`; its effects are required in addition to the native effects; absent or `None` executes no callback\n"
                )),
                None => {}
            }
            if !signature.effects.is_empty() {
                out.push_str(&format!(
                    "- effects: `{}`\n",
                    signature.effects.join("`, `")
                ));
            }
            out.push_str(&format!("- example: `{}`\n\n", signature.example));
        }
    }
    out
}

const MAX_HTML_MARKDOWN_BYTES: usize = 1024 * 1024;
const MAX_HTML_BODY_BYTES: usize = 6 * 1024 * 1024;

fn bounded_prefix(value: &str, maximum: usize) -> &str {
    let mut end = value.len().min(maximum);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

fn remote_url_start(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    (0..bytes.len()).find(|start| {
        bytes
            .get(*start..*start + 7)
            .is_some_and(|slice| slice.eq_ignore_ascii_case(b"http://"))
            || bytes
                .get(*start..*start + 8)
                .is_some_and(|slice| slice.eq_ignore_ascii_case(b"https://"))
    })
}

fn redact_remote_urls(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = remote_url_start(rest) {
        out.push_str(&rest[..start]);
        let mut end = rest.len();
        for (offset, character) in rest[start..].char_indices() {
            if offset > 0
                && (character.is_whitespace() || matches!(character, ')' | ']' | '>' | '"' | '\''))
            {
                end = start + offset;
                break;
            }
        }
        out.push_str("[remote URL omitted]");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn render_inline(value: &str) -> String {
    let value = redact_remote_urls(value);
    let mut out = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some(start) = rest.find(['`', '$']) {
        out.push_str(&escape_html(&rest[..start]));
        let delimiter = rest.as_bytes()[start] as char;
        let tail = &rest[start + 1..];
        if let Some(end) = tail.find(delimiter) {
            let content = escape_html(&tail[..end]);
            if delimiter == '`' {
                out.push_str(&format!("<code>{content}</code>"));
            } else {
                out.push_str(&format!(
                    "<span class=\"math\" role=\"math\">{content}</span>"
                ));
            }
            rest = &tail[end + 1..];
        } else {
            out.push_str(if delimiter == '`' { "&#96;" } else { "$" });
            rest = tail;
        }
    }
    out.push_str(&escape_html(rest));
    out
}

fn table_cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}

fn is_table_separator(line: &str) -> bool {
    let cells = table_cells(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let cell = cell.trim_matches(':');
            cell.len() >= 3 && cell.bytes().all(|byte| byte == b'-')
        })
}

fn render_table(lines: &[&str]) -> String {
    let mut out = String::from("<table><thead><tr>");
    for cell in table_cells(lines[0]) {
        out.push_str(&format!("<th>{}</th>", render_inline(cell)));
    }
    out.push_str("</tr></thead><tbody>");
    for line in &lines[2..] {
        out.push_str("<tr>");
        for cell in table_cells(line) {
            out.push_str(&format!("<td>{}</td>", render_inline(cell)));
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table>");
    out
}

fn push_html(out: &mut String, fragment: &str) -> bool {
    if out.len() + fragment.len() > MAX_HTML_BODY_BYTES - 256 {
        return false;
    }
    out.push_str(fragment);
    true
}

fn render_markdown(md: &str) -> String {
    let truncated_input = md.len() > MAX_HTML_MARKDOWN_BYTES;
    let md = bounded_prefix(md, MAX_HTML_MARKDOWN_BYTES);
    let lines = md.lines().collect::<Vec<_>>();
    let mut out = String::new();
    let (mut index, mut in_code, mut in_list, mut truncated) = (0, false, false, false);
    while index < lines.len() {
        let line = lines[index];
        if line.trim_start().starts_with("```") {
            let fragment = if in_code {
                in_code = false;
                "</code></pre>".to_string()
            } else {
                in_code = true;
                let language = line
                    .trim_start()
                    .trim_start_matches("```")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                    .take(32)
                    .collect::<String>();
                format!("<pre><code class=\"language-{language}\">")
            };
            truncated = !push_html(&mut out, &fragment);
            index += 1;
            if truncated {
                break;
            }
            continue;
        }
        if in_code {
            truncated = !push_html(
                &mut out,
                &format!("{}\n", escape_html(&redact_remote_urls(line))),
            );
            index += 1;
            if truncated {
                break;
            }
            continue;
        }
        if index + 1 < lines.len() && line.contains('|') && is_table_separator(lines[index + 1]) {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            let mut end = index + 2;
            while end < lines.len() && !lines[end].trim().is_empty() && lines[end].contains('|') {
                end += 1;
            }
            truncated = !push_html(&mut out, &render_table(&lines[index..end]));
            index = end;
            if truncated {
                break;
            }
            continue;
        }
        let list_item = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        if let Some(item) = list_item {
            if !in_list {
                in_list = true;
                out.push_str("<ul>");
            }
            truncated = !push_html(&mut out, &format!("<li>{}</li>", render_inline(item)));
        } else {
            if in_list {
                out.push_str("</ul>");
                in_list = false;
            }
            let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
            let fragment =
                if hashes > 0 && hashes <= 6 && line.as_bytes().get(hashes) == Some(&b' ') {
                    format!(
                        "<h{hashes}>{}</h{hashes}>",
                        render_inline(&line[hashes + 1..])
                    )
                } else if let Some(quote) = line.strip_prefix("> ") {
                    format!("<blockquote>{}</blockquote>", render_inline(quote))
                } else if line.trim().is_empty() {
                    String::new()
                } else {
                    format!("<p>{}</p>", render_inline(line))
                };
            truncated = !push_html(&mut out, &fragment);
        }
        index += 1;
        if truncated {
            break;
        }
    }
    if in_code {
        out.push_str("</code></pre>");
    }
    if in_list {
        out.push_str("</ul>");
    }
    if truncated || truncated_input {
        out.push_str("<p class=\"truncated\">Documentation truncated at the deterministic rendering limit.</p>");
    }
    out
}

/// A bounded, self-contained HTML page with no executable or remote content.
fn render_html(title: &str, md: &str) -> String {
    let title = escape_html(&redact_remote_urls(bounded_prefix(title, 1024)));
    let body = render_markdown(md);
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; img-src 'none'; font-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'"><meta name="referrer" content="no-referrer"><title>{title}</title>
<style id="sema-doc-style">:root{{color-scheme:light dark}}body{{max-width:56rem;margin:2rem auto;padding:0 1rem;font:16px/1.6 system-ui,sans-serif}}code,.math{{font-family:ui-monospace,monospace}}code{{background:#8882;padding:.1em .3em;border-radius:4px}}pre{{overflow:auto}}pre code{{display:block;padding:1rem}}table{{border-collapse:collapse}}td,th{{border:1px solid #8888;padding:.3em .6em;text-align:left}}blockquote{{border-left:4px solid #6b7cff;margin:0;padding:.5em 1em;background:#6b7cff12}}.math{{white-space:pre-wrap}}.truncated{{font-weight:700}}</style>
</head><body><main class="sema-doc">{body}</main></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_contained_html_is_deterministic_bounded_and_inert() {
        let markdown = format!(
            "# hostile\n<img src=\"https://example.invalid/x\">\n```text\nhttp://example.invalid/code\n```\n{}",
            "&\n".repeat(MAX_HTML_MARKDOWN_BYTES)
        );
        let html = render_html("https://example.invalid/title", &markdown);
        assert_eq!(
            html,
            render_html("https://example.invalid/title", &markdown)
        );
        assert!(html.len() <= MAX_HTML_BODY_BYTES + 2048, "{}", html.len());
        assert!(html.contains("Documentation truncated"));
        assert!(!html.contains("http://") && !html.contains("https://"));
        assert!(!html.contains("<script") && html.contains("&lt;img"));
    }

    #[test]
    fn pub_bindings_render_with_their_comment_docs() {
        let src = "\"\"\"Constants.\"\"\"\n\n# Speed of light in vacuum (exact), m/s.\npub c_light = physical_constant(\"c_light\")\nprivate_value = 1\n";
        let module = parser::parse(src).unwrap();
        let md = render_module("units", src, &module, false);
        assert!(md.contains("## `pub c_light`"), "{md}");
        assert!(
            md.contains("pub c_light = physical_constant(\"c_light\")"),
            "{md}"
        );
        assert!(
            md.contains("Speed of light in vacuum (exact), m/s."),
            "{md}"
        );
        assert!(!md.contains("private_value"), "{md}");
    }
}
