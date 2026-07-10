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
//!   --html    also render a self-contained HTML page (KaTeX + marked).

use std::path::PathBuf;
use std::process::ExitCode;

use sema_core::ast::*;
use sema_core::parser;

pub fn cmd_doc(args: &[String]) -> ExitCode {
    let project = match args.iter().find(|a| !a.starts_with("--")) {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("usage: sema doc <project> [--out DIR] [--skills] [--html]");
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

    // A standard project keeps modules in `src/`; fall back to the dir itself
    // (e.g. the SDK's `sdk/sema/`).
    let src_dir = if project.join("src").is_dir() {
        project.join("src")
    } else {
        project.clone()
    };
    let entries = match std::fs::read_dir(&src_dir) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("sema doc: cannot read {}: {e}", src_dir.display());
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("sema doc: {e}");
        return ExitCode::FAILURE;
    }

    let mut modules: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().map(|e| e == "sema").unwrap_or(false) {
            modules.push((p.file_stem().unwrap().to_string_lossy().to_string(), p));
        }
    }
    modules.sort();

    let mut index = String::from("# API documentation\n\n");
    let mut count = 0;
    for (name, path) in &modules {
        let src = std::fs::read_to_string(path).unwrap_or_default();
        let module = match parser::parse(&src) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("sema doc: {}: parse error: {}", path.display(), e.message);
                continue;
            }
        };
        let md = render_module(name, &module, skills);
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

fn render_module(name: &str, module: &Module, skills: bool) -> String {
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
            DeclKind::Def(f) => {
                out.push_str(&render_fn(f, docstring(&f.body).as_deref().unwrap_or("")))
            }
            DeclKind::Agent(a) => out.push_str(&render_callable(
                "agent",
                &a.callable,
                docstring(&a.callable.body).as_deref().unwrap_or(""),
            )),
            DeclKind::Circuit(c) => out.push_str(&render_callable(
                "circuit",
                &c.callable,
                docstring(&c.callable.body).as_deref().unwrap_or(""),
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
            _ => {}
        }
    }
    out
}

fn render_fn(f: &FnDef, doc: &str) -> String {
    render_callable("def", f, doc)
}

fn render_callable(kind: &str, f: &FnDef, doc: &str) -> String {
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
    if let Some(effs) = &f.effects {
        s.push_str(&format!("**Effects** `{}`\n\n", render_effects(effs)));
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
    if let Some(effs) = &f.effects {
        s.push_str(&format!(" {}", render_effects(effs)));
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
            let e = effects
                .as_ref()
                .map(|e| format!(" {}", render_effects(e)))
                .unwrap_or_default();
            format!("({ps}) -> {}{e}", render_type(ret))
        }
        TypeKind::None => "None".to_string(),
    }
}

fn render_effects(effs: &[Effect]) -> String {
    let items: Vec<String> = effs.iter().map(|e| e.path.join(".")).collect();
    format!("!{{{}}}", items.join(", "))
}

// ---- native-module reflection (registry-driven) -----------------------------

/// One documentation page per native namespace, rendered from the signature
/// registry (`sema_runtime::native_registry`) — the authoritative table also
/// consumed by `sema check` and the LSP. Returns (file stem, title, markdown).
fn render_native_pages() -> Vec<(String, String, String)> {
    use sema_runtime::native_registry::NativeModule;
    [
        (
            NativeModule::Math,
            "native-math",
            "math (native)",
            "Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).",
        ),
        (
            NativeModule::Builtin,
            "native-builtins",
            "native builtins",
            "Ambient constructors and tensor/embedding builtins — no import required.",
        ),
        (
            NativeModule::Equation,
            "native-equation",
            "equation operators",
            "Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.",
        ),
    ]
    .into_iter()
    .map(|(module, stem, title, intro)| {
        (
            stem.to_string(),
            title.to_string(),
            render_native_page(module, title, intro),
        )
    })
    .collect()
}

fn render_native_page(
    module: sema_runtime::native_registry::NativeModule,
    title: &str,
    intro: &str,
) -> String {
    use sema_runtime::native_registry::{self, KeywordPolicy};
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
                KeywordPolicy::Only(allowed) => {
                    out.push_str(&format!("- keywords: `{}`\n", allowed.join("`, `")));
                }
            }
            if !signature.effects.is_empty() {
                out.push_str(&format!("- effects: `{}`\n", signature.effects.join("`, `")));
            }
            out.push_str(&format!("- example: `{}`\n\n", signature.example));
        }
    }
    out
}

/// A self-contained HTML page: renders the Markdown with marked + KaTeX (the
/// "nice page" — admonitions, code blocks, and LaTeX).
fn render_html(title: &str, md: &str) -> String {
    let escaped = md
        .replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${");
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{title}</title>
<link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/katex@0.16/dist/katex.min.css">
<script src="https://cdn.jsdelivr.net/npm/marked/marked.min.js"></script>
<script src="https://cdn.jsdelivr.net/npm/katex@0.16/dist/katex.min.js"></script>
<script src="https://cdn.jsdelivr.net/npm/katex@0.16/dist/contrib/auto-render.min.js"></script>
<style>body{{max-width:56rem;margin:2rem auto;font:16px/1.6 system-ui;padding:0 1rem}}
code{{background:#f4f4f5;padding:.1em .3em;border-radius:4px}}
pre code{{display:block;padding:1rem;overflow:auto}}
table{{border-collapse:collapse}}td,th{{border:1px solid #ddd;padding:.3em .6em}}
blockquote{{border-left:4px solid #6b7cff;margin:0;padding:.5em 1em;background:#f6f7ff}}</style>
</head><body><div id="c"></div>
<script>const md=`{escaped}`;document.getElementById('c').innerHTML=marked.parse(md);
renderMathInElement(document.body,{{delimiters:[{{left:'$$',right:'$$',display:true}},{{left:'$',right:'$',display:false}}]}});</script>
</body></html>"#
    )
}
