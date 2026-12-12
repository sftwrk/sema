//! One non-executing, project-aware semantic snapshot for LSP and graph consumers.
use sema_core::ast::*;
use sema_core::math_ast::*;
use sema_core::span::{SourceMap, Span};
use sema_core::token::{Tok, Token};
use sema_runtime::loader::{StaticCatalog, StaticSource, StaticSourceCache};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
mod lint;
pub use lint::{lint_project, lint_rules};
use lint::{lint_settings, LintOverride};

pub fn file_uri(path: &Path) -> String {
    url::Url::from_file_path(path)
        .map(|u| u.to_string())
        .unwrap_or_default()
}
pub fn uri_path(uri: &str) -> Option<PathBuf> {
    url::Url::parse(uri).ok()?.to_file_path().ok()
}
pub fn position(src: &str, offset: u32) -> Value {
    let mut end = (offset as usize).min(src.len());
    while !src.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = &src[..end];
    let line = prefix.bytes().filter(|b| *b == b'\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .encode_utf16()
        .count();
    json!({"line":line,"character":column})
}
pub fn offset(src: &str, pos: &Value) -> u32 {
    let line = pos["line"].as_u64().unwrap_or(0) as usize;
    let column = pos["character"].as_u64().unwrap_or(0) as usize;
    let mut start = 0;
    for (index, text) in src.split('\n').enumerate() {
        if index == line {
            let mut units = 0;
            for (byte, ch) in text.char_indices() {
                if units + ch.len_utf16() > column || ch == '\r' {
                    return (start + byte) as u32;
                }
                units += ch.len_utf16();
            }
            return (start + text.len()) as u32;
        }
        start += text.len() + 1;
    }
    src.len() as u32
}
pub fn range(src: &str, span: Span) -> Value {
    json!({"start":position(src,span.start),"end":position(src,span.end)})
}
fn span(start: u32, end: u32) -> Span {
    Span { start, end }
}
fn covers(s: Span, at: u32) -> bool {
    s.start <= at && at < s.end
}

fn digest_id(prefix: &str, hash: Sha256) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut id = String::with_capacity(prefix.len() + 64);
    id.push_str(prefix);
    for byte in hash.finalize() {
        id.push(HEX[(byte >> 4) as usize] as char);
        id.push(HEX[(byte & 15) as usize] as char);
    }
    id
}
fn module_identity(project: &str, name: &str, uri: &str) -> String {
    let mut hash = Sha256::new();
    for part in [project, name, uri] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    digest_id("m:", hash)
}
fn symbol_identity(module: &str, owner: u32, selection: Span) -> String {
    let mut hash = Sha256::new();
    hash.update(module.as_bytes());
    for value in [owner, selection.start, selection.end] {
        hash.update(value.to_le_bytes());
    }
    digest_id("s:", hash)
}
fn project_key(project: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(project.as_bytes());
    digest_id("", hash)
}
fn virtual_uri(kind: &str, name: &str, key: &str) -> String {
    format!("sema:{kind}/{name}.sema?project={key}")
}
fn virtual_project(uri: &str) -> Option<String> {
    let uri = url::Url::parse(uri).ok()?;
    if uri.scheme() != "sema" {
        return None;
    }
    uri.query_pairs()
        .find(|(name, _)| name == "project")
        .map(|(_, key)| key.into_owned())
}
fn embedded_uri_source(uri: &str) -> Option<&'static str> {
    let uri = url::Url::parse(uri).ok()?;
    if uri.scheme() != "sema" {
        return None;
    }
    sema_runtime::loader::embedded_source(
        uri.path().strip_prefix("stdlib/")?.strip_suffix(".sema")?,
    )
}

/// Workspace search is bounded independently of the loader, does not follow
/// links and does not descend dependency stores or generated/cache directories.
pub fn discover_projects(root: &Path) -> Result<Vec<PathBuf>, String> {
    let metadata = std::fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("workspace root must be a real directory, not a symlink".into());
    }
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut pending = vec![(root, 0usize)];
    let mut roots = Vec::new();
    let mut entries = 0;
    let mut dirs = 0;
    while let Some((dir, depth)) = pending.pop() {
        dirs += 1;
        if dirs > 2048 || depth > 32 {
            return Err("workspace discovery exceeds directory/depth limit".into());
        }
        if dir.join("sema.toml").is_file() {
            roots.push(dir.clone());
        }
        let mut children = Vec::new();
        for item in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            entries += 1;
            if entries > 16384 {
                return Err("workspace discovery exceeds 16384 entries".into());
            }
            let item = item.map_err(|e| e.to_string())?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.')
                || matches!(
                    name.as_ref(),
                    "node_modules" | "target" | "dist" | "build" | "__pycache__" | "vendor"
                )
            {
                continue;
            }
            if item.file_type().map_err(|e| e.to_string())?.is_dir() {
                children.push(item.path());
            }
        }
        children.sort();
        pending.extend(children.into_iter().rev().map(|p| (p, depth + 1)));
    }
    roots.sort();
    if roots.is_empty() {
        return Err("no sema.toml project found in bounded workspace discovery".into());
    }
    Ok(roots)
}
pub fn nearest_project(path: &Path) -> Option<PathBuf> {
    path.parent()?
        .ancestors()
        .find(|p| p.join("sema.toml").is_file())
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Symbol(usize),
    Module(usize),
}
struct ModuleData {
    source: StaticSource,
    map: SourceMap,
    source_hash: std::cell::OnceCell<String>,
    uri: String,
    id: String,
    tokens: std::sync::Arc<Vec<Token>>,
    scope: usize,
    public: BTreeSet<String>,
}

impl ModuleData {
    fn position(&self, offset: u32) -> Value {
        let text = &self.source.text;
        let mut end = (offset as usize).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let (line, byte_column) = self.map.locate(end as u32);
        let start = end - (byte_column as usize - 1);
        json!({"line":line-1,"character":text[start..end].encode_utf16().count()})
    }
    fn range(&self, span: Span) -> Value {
        json!({"start":self.position(span.start),"end":self.position(span.end)})
    }
    fn tokens_in(&self, span: Span) -> &[Token] {
        let start = self
            .tokens
            .partition_point(|token| token.span.start < span.start);
        let end = self
            .tokens
            .partition_point(|token| token.span.start < span.end)
            .max(start);
        &self.tokens[start..end]
    }
}
struct Scope {
    parent: Option<usize>,
    module: usize,
    owner: Option<usize>,
    span: Span,
    bindings: BTreeMap<String, Vec<usize>>,
    implicit_receiver: Option<usize>,
}
struct Symbol {
    id: String,
    module: usize,
    scope: usize,
    name: String,
    kind: u32,
    span: Span,
    selection: Span,
    owner: Option<usize>,
    target: Option<Target>,
    ty: Option<Vec<String>>,
    constructor: Option<Vec<String>>,
    inferred_type: bool,
    receiver: Option<usize>,
    signature: Option<String>,
    parameters: Vec<String>,
    documentation: Option<String>,
    declared: Option<Vec<String>>,
    inferred: Option<Vec<String>>,
    public: bool,
    ambiguous: bool,
    parameter: bool,
}
#[derive(Clone)]
struct Use {
    module: usize,
    scope: usize,
    span: Span,
    path: Vec<String>,
    owner: Option<usize>,
    call: Option<Span>,
    type_of: Option<usize>,
    type_reference: bool,
    implementation: Option<usize>,
    target: Option<Target>,
    binding: Option<usize>,
    read: bool,
    declaration: bool,
}
struct Import {
    module: usize,
    path: Vec<String>,
    names: Option<Vec<(String, Option<String>)>>,
    alias: Option<String>,
    span: Span,
    foreign: bool,
}
struct KeywordUse {
    call: usize,
    name: String,
    span: Span,
}

pub struct Snapshot {
    root: PathBuf,
    project: String,
    project_key: String,
    package: String,
    aliases: BTreeMap<String, String>,
    modules: Vec<ModuleData>,
    available: Vec<(String, Option<PathBuf>, &'static str)>,
    scopes: Vec<Scope>,
    symbols: Vec<Symbol>,
    uses: Vec<Use>,
    imports: Vec<Import>,
    keywords: Vec<KeywordUse>,
    edges: Vec<Value>,
    unresolved: Vec<Value>,
    diagnostics: Vec<Value>,
    resources: Vec<Value>,
    limitations: BTreeSet<String>,
    complete: bool,
    lint_options: sema_runtime::lint::LintOptions,
    lint_records: Vec<(usize, sema_runtime::lint::LintDiagnostic)>,
    generation: u64,
}
impl Snapshot {
    pub fn build(catalog: StaticCatalog, generation: u64) -> Self {
        let analysis = sema_runtime::check::analyze_catalog(&catalog);
        let project = file_uri(&catalog.root);
        let project_key = project_key(&project);
        let mut this = Self {
            root: catalog.root,
            project,
            package: catalog.package,
            aliases: catalog.aliases,
            project_key,
            lint_options: catalog.lint_options,
            lint_records: Vec::new(),
            available: catalog.available,
            modules: Vec::new(),
            scopes: Vec::new(),
            symbols: Vec::new(),
            uses: Vec::new(),
            imports: Vec::new(),
            keywords: Vec::new(),
            edges: Vec::new(),
            unresolved: Vec::new(),
            diagnostics: Vec::new(),
            resources: Vec::new(),
            limitations: BTreeSet::new(),
            complete: true,
            generation,
        };
        for source in catalog.sources {
            let index = this.modules.len();
            let uri = source
                .path
                .as_deref()
                .map(file_uri)
                .unwrap_or_else(|| virtual_uri("stdlib", &source.name, &this.project_key));
            let id = module_identity(&this.project, &source.name, &uri);
            let tokens = source.tokens.clone();
            let public = source
                .module
                .as_deref()
                .map(sema_runtime::check::public_names)
                .unwrap_or_default();
            let scope = this.scope(None, index, None, span(0, source.text.len() as u32));
            if source.error.is_some() {
                this.complete = false;
            }
            let map = SourceMap::new(&source.text);
            this.modules.push(ModuleData {
                source,
                map,
                source_hash: Default::default(),
                uri,
                id,
                tokens,
                scope,
                public,
            });
        }
        for m in 0..this.modules.len() {
            let ast = this.modules[m].source.module.clone();
            if let Some(ast) = ast {
                let scope = this.modules[m].scope;
                for decl in &ast.decls {
                    this.decl(scope, decl);
                }
            }
        }
        this.native_sources();
        this.embedded_native_exports();
        this.link_imports();
        this.resolve_uses();
        match analysis {
            Ok(analysis) => {
                for symbol in &mut this.symbols {
                    if this.complete && symbol.inferred.is_none() {
                        symbol.inferred = analysis
                            .effects
                            .get(&this.modules[symbol.module].source.name)
                            .and_then(|rows| rows.get(&symbol.span.start))
                            .map(|row| row.iter().cloned().collect());
                    }
                }
                for diagnostic in analysis.diagnostics {
                    if let Some(module) = this.modules.iter().find(|m| {
                        m.source
                            .path
                            .as_ref()
                            .is_some_and(|p| p.to_string_lossy() == diagnostic.file)
                    }) {
                        let src = &module.source.text;
                        let start = src
                            .split_inclusive('\n')
                            .take(diagnostic.line.saturating_sub(1) as usize)
                            .map(str::len)
                            .sum::<usize>()
                            + diagnostic.col.saturating_sub(1) as usize;
                        let start = start.min(src.len()) as u32;
                        this.diagnostics.push(json!({"uri":module.uri,"range":module.range(span(start,start)),
                            "severity":if diagnostic.severity == sema_runtime::check::Severity::Error {1} else {2},
                            "source":"sema","code":"static-check","message":diagnostic.message}));
                    }
                }
            }
            Err(message) => {
                this.complete = false;
                this.diagnostics.push(json!({"uri":file_uri(&this.root.join("sema.toml")),"range":range("",span(0,0)),"severity":1,"code":"manifest","message":message}));
            }
        }
        this.limitations.insert("Dynamic dispatch, generated/foreign code and runtime-created values are not a complete static reference set.".into());
        this.refresh_lint();
        this
    }
    fn scope(
        &mut self,
        parent: Option<usize>,
        module: usize,
        owner: Option<usize>,
        extent: Span,
    ) -> usize {
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent,
            module,
            owner,
            span: extent,
            bindings: BTreeMap::new(),
            implicit_receiver: None,
        });
        id
    }
    fn child(&mut self, parent: usize, owner: Option<usize>, extent: Span) -> usize {
        self.scope(
            Some(parent),
            self.scopes[parent].module,
            owner.or(self.scopes[parent].owner),
            extent,
        )
    }
    fn token_name(&self, m: usize, name: &str, extent: Span, last: bool) -> Option<Span> {
        let mut found = self.modules[m]
            .tokens_in(extent)
            .iter()
            .filter(|t| t.span.end <= extent.end)
            .filter(|t| matches!(&t.tok,Tok::Ident(n) if n==name));
        if last {
            found.next_back().map(|t| t.span)
        } else {
            found.next().map(|t| t.span)
        }
    }
    fn header_name(&self, m: usize, name: &str, extent: Span) -> Option<Span> {
        let tokens = self.modules[m].tokens_in(extent);
        let mut previous: Option<&Tok> = None;
        for token in tokens.iter().filter(|t| t.span.end <= extent.end) {
            if matches!(&token.tok,Tok::Ident(n) if n==name) {
                if matches!(previous, Some(Tok::Kw(_))) {
                    return Some(token.span);
                }
            }
            previous = Some(&token.tok);
        }
        self.token_name(m, name, extent, false)
    }
    fn add(
        &mut self,
        scope: usize,
        name: &str,
        kind: u32,
        extent: Span,
        selection: Option<Span>,
        reuse: bool,
    ) -> Option<usize> {
        let m = self.scopes[scope].module;
        let Some(selection) = selection else {
            self.limitations.insert(format!(
                "Unmapped declaration {name} in {}",
                self.modules[m].uri
            ));
            return None;
        };
        if reuse {
            if let Some(existing) = self.scopes[scope]
                .bindings
                .get(name)
                .and_then(|s| s.first())
                .copied()
            {
                self.uses.push(Use {
                    module: m,
                    scope,
                    span: selection,
                    path: vec![name.into()],
                    owner: self.scopes[scope].owner,
                    call: None,
                    type_of: None,
                    type_reference: false,
                    implementation: None,
                    target: Some(Target::Symbol(existing)),
                    binding: Some(existing),
                    declaration: true,
                    read: false,
                });
                self.symbols[existing].ambiguous = true;
                return Some(existing);
            }
        }
        let id = self.symbols.len();
        let owner_start = self.scopes[scope]
            .owner
            .map(|id| self.symbols[id].selection.start)
            .unwrap_or(0);
        let public = if scope == self.modules[m].scope {
            self.modules[m].public.contains(name)
        } else {
            matches!(kind, 6 | 8 | 22)
                && self.scopes[scope]
                    .owner
                    .is_some_and(|owner| self.symbols[owner].public)
        };
        self.symbols.push(Symbol {
            id: symbol_identity(&self.modules[m].id, owner_start, selection),
            module: m,
            scope,
            name: name.into(),
            kind,
            span: extent,
            selection,
            owner: self.scopes[scope].owner,
            target: None,
            ty: None,
            constructor: None,
            inferred_type: false,
            receiver: None,
            signature: None,
            parameters: Vec::new(),
            documentation: None,
            declared: None,
            inferred: None,
            public,
            ambiguous: false,
            parameter: false,
        });
        self.scopes[scope]
            .bindings
            .entry(name.into())
            .or_default()
            .push(id);
        self.uses.push(Use {
            module: m,
            scope,
            span: selection,
            path: vec![name.into()],
            owner: self.scopes[scope].owner,
            call: None,
            type_of: None,
            type_reference: false,
            implementation: None,
            target: Some(Target::Symbol(id)),
            binding: Some(id),
            declaration: true,
            read: false,
        });
        Some(id)
    }
    fn reference(
        &mut self,
        scope: usize,
        path: Vec<String>,
        location: Span,
        call: Option<Span>,
    ) -> usize {
        let id = self.uses.len();
        self.uses.push(Use {
            module: self.scopes[scope].module,
            scope,
            span: location,
            path,
            owner: self.scopes[scope].owner,
            call,
            type_of: None,
            type_reference: false,
            implementation: None,
            target: None,
            binding: None,
            declaration: false,
            read: true,
        });
        id
    }
    fn decl(&mut self, scope: usize, decl: &Decl) {
        let m = self.scopes[scope].module;
        match &decl.kind {
            DeclKind::Import {
                module,
                names,
                alias,
                membrane,
                ..
            } => self.imports.push(Import {
                module: m,
                path: module.clone(),
                names: names.clone(),
                alias: alias.clone(),
                span: decl.span,
                foreign: membrane.is_foreign(),
            }),
            DeclKind::Def(f) | DeclKind::Provide(f, _) => {
                self.function(scope, f, None);
            }
            DeclKind::Agent(a) => {
                self.function(scope, &a.callable, None);
            }
            DeclKind::Circuit(a) => {
                self.function(scope, &a.callable, None);
            }
            DeclKind::Struct(s) => {
                let id = self.add(
                    scope,
                    &s.name,
                    23,
                    decl.span,
                    self.header_name(m, &s.name, decl.span),
                    false,
                );
                let child = self.child(scope, id, decl.span);
                self.type_parameters(child, &s.type_params, decl.span);
                for trait_name in &s.traits {
                    self.implements(scope, id, trait_name, decl.span);
                }
                for field in &s.fields {
                    self.field(child, field);
                }
                self.block(child, &s.items, id);
            }
            DeclKind::Enum(s) => {
                let id = self.add(
                    scope,
                    &s.name,
                    10,
                    decl.span,
                    self.header_name(m, &s.name, decl.span),
                    false,
                );
                let child = self.child(scope, id, decl.span);
                self.type_parameters(child, &s.type_params, decl.span);
                for trait_name in &s.traits {
                    self.implements(scope, id, trait_name, decl.span);
                }
                for variant in &s.variants {
                    let v = self.add(
                        child,
                        &variant.name,
                        22,
                        variant.span,
                        self.token_name(m, &variant.name, variant.span, false),
                        false,
                    );
                    let nested = self.child(child, v, variant.span);
                    self.params(nested, &variant.params);
                }
                self.block(child, &s.items, id);
            }
            DeclKind::Trait(s) | DeclKind::Suite(s) => {
                let kind = if matches!(decl.kind, DeclKind::Trait(_)) {
                    11
                } else {
                    23
                };
                let id = self.add(
                    scope,
                    &s.name,
                    kind,
                    decl.span,
                    self.header_name(m, &s.name, decl.span),
                    false,
                );
                let child = self.child(scope, id, decl.span);
                if let Some(at) = &s.at {
                    self.expr(scope, at);
                }
                if let Some(on) = &s.on {
                    let header = span(
                        decl.span.start,
                        s.body
                            .first()
                            .map(|stmt| stmt.span.start)
                            .unwrap_or(decl.span.end),
                    );
                    if s.kw == SuiteKind::Trait {
                        for name in on {
                            self.implements(scope, id, name, header);
                        }
                    } else if let Some(name) = on.last() {
                        if let Some(at) = self.token_name(m, name, header, true) {
                            self.reference(child, on.clone(), at, None);
                        }
                    }
                }
                self.block(child, &s.body, id);
                if s.kw == SuiteKind::Policy {
                    let helpers: Vec<_> = self.scopes[child]
                        .bindings
                        .iter()
                        .filter(|(_, ids)| {
                            ids.iter()
                                .any(|id| matches!(self.symbols[*id].kind, 6 | 12))
                        })
                        .map(|(name, ids)| (name.clone(), ids.clone()))
                        .collect();
                    for (name, ids) in helpers {
                        self.scopes[scope]
                            .bindings
                            .entry(name)
                            .or_default()
                            .extend(ids);
                    }
                }
            }
            DeclKind::Impl(s) => {
                let name = s.for_type.canonical();
                let id = self.add(
                    scope,
                    &format!("impl {name}"),
                    11,
                    decl.span,
                    Some(s.for_type.span),
                    false,
                );
                if let Some(id) = id {
                    self.symbols[id].ty = type_path(&s.for_type);
                }
                self.ty(scope, &s.for_type, id);
                if let Some(trait_name) = &s.trait_name {
                    self.implements(scope, id, trait_name, decl.span);
                }
                let child = self.child(scope, id, decl.span);
                self.block(child, &s.items, id);
            }
            DeclKind::Equation(eq) => {
                let id = self.add(
                    scope,
                    &eq.name,
                    12,
                    decl.span,
                    self.header_name(m, &eq.name, decl.span),
                    false,
                );
                let child = self.child(scope, id, decl.span);
                self.params(child, &eq.params);
                if let Some(ret) = &eq.ret {
                    self.ty(scope, ret, id);
                }
                self.math_items(child, &eq.body);
            }
            DeclKind::Theorem(eq) => {
                let id = self.add(
                    scope,
                    &eq.name,
                    12,
                    decl.span,
                    self.header_name(m, &eq.name, decl.span),
                    false,
                );
                let child = self.child(scope, id, decl.span);
                self.params(child, &eq.params);
                self.math_items(child, &eq.body);
            }
            DeclKind::Stmt(stmt) => self.block(scope, std::slice::from_ref(stmt), None),
            DeclKind::Test { body, .. } => {
                let child = self.child(scope, None, decl.span);
                self.block(child, body, None);
            }
            DeclKind::Model { name, args, .. } => {
                self.add(
                    scope,
                    name,
                    13,
                    decl.span,
                    self.token_name(m, name, decl.span, false),
                    false,
                );
                self.args(scope, args);
            }
            DeclKind::PolicyAttach { name } => {
                let path: Vec<_> = name.split('.').map(str::to_owned).collect();
                if let Some(leaf) = path.last() {
                    if let Some(at) = self.token_name(m, leaf, decl.span, true) {
                        self.reference(scope, path, at, None);
                    }
                }
            }
            DeclKind::Bridge(b) => {
                self.add(
                    scope,
                    &b.name,
                    23,
                    decl.span,
                    self.header_name(m, &b.name, decl.span),
                    false,
                );
                if let Some(path) = &b.from {
                    self.resource(m, decl.span, "bridge-source", Some(path), true);
                }
            }
            DeclKind::Operator(o) => {
                let child = self.child(scope, None, decl.span);
                self.params(child, &o.params);
                self.block(child, &o.body, None);
            }
            _ => {}
        }
    }
    fn type_parameters(&mut self, scope: usize, params: &[TypeParam], extent: Span) {
        let m = self.scopes[scope].module;
        for param in params {
            self.add(
                scope,
                &param.name,
                26,
                extent,
                self.token_name(m, &param.name, extent, false),
                false,
            );
            for bound in &param.bounds {
                if let Some(s) = self.token_name(m, bound, extent, false) {
                    self.reference(scope, vec![bound.clone()], s, None);
                }
            }
        }
    }
    fn function(&mut self, scope: usize, f: &FnDef, receiver: Option<usize>) -> Option<usize> {
        let m = self.scopes[scope].module;
        let id = self.add(
            scope,
            &f.name,
            if receiver.is_some() { 6 } else { 12 },
            f.span,
            self.header_name(m, &f.name, f.span),
            false,
        );
        if let Some(id) = id {
            let end = f.body.first().map(|s| s.span.start).unwrap_or(f.span.end) as usize;
            self.symbols[id].signature = self.modules[m]
                .source
                .text
                .get(f.span.start as usize..end)
                .map(|s| s.trim().trim_end_matches(':').to_string());
            let receiver_param = usize::from(
                receiver.is_some() && f.params.first().is_some_and(|p| p.name == "self"),
            );
            self.symbols[id].parameters = f
                .params
                .iter()
                .skip(receiver_param)
                .map(|p| p.name.clone())
                .collect();
            self.symbols[id].declared = match &f.effects {
                EffectRow::Declared(row) => Some(row.iter().map(|e| e.path.join(".")).collect()),
                EffectRow::Wildcard(_) => Some(vec!["*".into()]),
                EffectRow::Inferred => None,
            };
            self.symbols[id].ty = f.ret.as_ref().and_then(type_path);
            self.symbols[id].documentation = f.body.iter().find_map(|s| {
                if let StmtKind::Sem { target: None, text } = &s.kind {
                    Some(text.clone())
                } else {
                    None
                }
            });
        }
        for decorator in &f.decorators {
            if sema_runtime::check::symbolic_decorator(&decorator.name) {
                continue;
            }
            let end = self.modules[m]
                .tokens_in(decorator.span)
                .iter()
                .find(|token| {
                    token.span.end <= decorator.span.end && matches!(token.tok, Tok::LParen)
                })
                .map(|token| token.span.start)
                .unwrap_or(decorator.span.end);
            if let Some(name) = decorator.name.last() {
                if let Some(at) = self.token_name(m, name, span(decorator.span.start, end), true) {
                    let reference = self.reference(scope, decorator.name.clone(), at, None);
                    self.uses[reference].owner = id;
                }
            }
            if let Some(args) = &decorator.args {
                self.args(scope, args);
            }
        }
        let header_uses = self.uses.len();
        if let Some(ret) = &f.ret {
            self.ty(scope, ret, None);
        }
        if let Some(by) = &f.by {
            self.expr(scope, by);
        }
        for usage in &mut self.uses[header_uses..] {
            usage.owner = id;
        }
        let child = self.child(scope, id, f.span);
        self.type_parameters(child, &f.type_params, f.span);
        self.params(child, &f.params);
        if let Some(receiver) = receiver {
            if f.params.first().is_some_and(|param| param.name == "self") {
                if let Some(binding) = self.scopes[child]
                    .bindings
                    .get("self")
                    .and_then(|v| v.first())
                    .copied()
                {
                    self.symbols[binding].receiver = Some(receiver);
                }
            } else if !self.scopes[child].bindings.contains_key("self") {
                self.scopes[child].implicit_receiver = Some(receiver);
            }
        }
        if let Some(last_default) = f.params.iter().rposition(|param| param.default.is_some()) {
            let end = f
                .body
                .first()
                .map(|stmt| stmt.span.start)
                .unwrap_or(f.span.end);
            // Defaults execute before the current/later parameters and body
            // locals exist. Prefix scopes share real parameter symbols, never
            // synthetic declaration spans, and remain immutable once indexed.
            let mut defaults = self.child(scope, id, span(f.span.start, end));
            self.scopes[defaults].implicit_receiver = receiver;
            for parameter in &f.type_params {
                if let Some(bindings) = self.scopes[child].bindings.get(&parameter.name).cloned() {
                    self.scopes[defaults]
                        .bindings
                        .insert(parameter.name.clone(), bindings);
                }
            }
            for (index, param) in f.params.iter().take(last_default + 1).enumerate() {
                if let Some(default) = &param.default {
                    self.expr(defaults, default);
                }
                if index < last_default {
                    let next = self.child(defaults, id, span(param.span.end, end));
                    if let Some(bindings) = self.scopes[child].bindings.get(&param.name).cloned() {
                        self.scopes[next]
                            .bindings
                            .insert(param.name.clone(), bindings);
                    }
                    defaults = next;
                }
            }
        }
        if let Some(path) = &f.from {
            self.resource(m, f.span, "ported-source", Some(path), true);
        }
        if !f.sig_only {
            self.block(child, &f.body, None);
        }
        id
    }
    fn params(&mut self, scope: usize, params: &[Param]) {
        let m = self.scopes[scope].module;
        for p in params {
            let id = self.add(
                scope,
                &p.name,
                13,
                p.span,
                self.token_name(m, &p.name, p.span, false),
                false,
            );
            if let Some(id) = id {
                self.symbols[id].parameter = true;
            }
            if let Some(ty) = &p.ty {
                self.ty(scope, ty, id);
            }
        }
    }
    fn field(&mut self, scope: usize, field: &FieldDecl) {
        let m = self.scopes[scope].module;
        let id = self.add(
            scope,
            &field.name,
            8,
            field.span,
            self.token_name(m, &field.name, field.span, false),
            true,
        );
        self.ty(scope, &field.ty, id);
        if let Some(value) = &field.default {
            self.expr(scope, value);
        }
        if let Some(value) = &field.where_ {
            self.expr(scope, value);
        }
    }
    fn ty(&mut self, scope: usize, ty: &Type, binding: Option<usize>) {
        if let Some(binding) = binding {
            let path = type_path(ty);
            let symbol = &mut self.symbols[binding];
            symbol.ty = if symbol.ambiguous && symbol.ty != path {
                None
            } else {
                path
            };
        }
        match &ty.kind {
            TypeKind::Named { path, args } => {
                let m = self.scopes[scope].module;
                if let Some(name) = path.last() {
                    if let Some(at) = self.token_name(m, name, ty.span, false) {
                        let u = self.reference(scope, path.clone(), at, None);
                        self.uses[u].type_of = binding;
                        self.uses[u].type_reference = true;
                    }
                }
                for arg in args {
                    self.ty(scope, arg, None);
                }
            }
            TypeKind::Tuple(items) | TypeKind::Union(items) => {
                for item in items {
                    self.ty(scope, item, None);
                }
            }
            TypeKind::Fn { params, ret, .. } => {
                for p in params {
                    self.ty(scope, p, None);
                }
                self.ty(scope, ret, None);
            }
            TypeKind::None => {}
        }
    }
    fn implements(&mut self, scope: usize, id: Option<usize>, name: &str, extent: Span) {
        let m = self.scopes[scope].module;
        let path = name.split('.').map(str::to_owned).collect::<Vec<_>>();
        if let Some(at) = self.token_name(m, path.last().unwrap_or(&String::new()), extent, false) {
            let u = self.reference(scope, path, at, None);
            self.uses[u].implementation = id;
            self.uses[u].type_reference = true;
        }
    }
    fn bind_pattern(&mut self, scope: usize, p: &Pattern) {
        let m = self.scopes[scope].module;
        match &p.kind {
            PatternKind::Bind(name) => {
                self.add(
                    scope,
                    name,
                    13,
                    p.span,
                    self.token_name(m, name, p.span, false),
                    true,
                );
            }
            PatternKind::Tuple(items) | PatternKind::Or(items) => {
                for item in items {
                    self.bind_pattern(scope, item);
                }
            }
            PatternKind::Ctor { path, args, fields } => {
                if let Some(name) = path.last() {
                    if let Some(at) = self.token_name(m, name, p.span, false) {
                        self.reference(scope, path.clone(), at, None);
                    }
                }
                for item in args {
                    self.bind_pattern(scope, item);
                }
                for (_, item) in fields {
                    self.bind_pattern(scope, item);
                }
            }
            PatternKind::Regex(pattern) => {
                let source = &self.modules[m].source.text;
                let start = p.span.start as usize;
                let body = source.get(start..p.span.end as usize).and_then(|literal| {
                    let quote = literal.as_bytes().get(2).copied()?;
                    let width = if literal.as_bytes().get(2..5) == Some(&[quote, quote, quote]) {
                        3
                    } else {
                        1
                    };
                    let body = start + 2 + width;
                    (source.get(body..body + pattern.len()) == Some(pattern.as_str()))
                        .then_some(body)
                });
                if let Some(body) = body {
                    for (name, at) in sema_runtime::check::regex_capture_spans(pattern) {
                        let at = span(body as u32 + at.start, body as u32 + at.end);
                        self.add(scope, &name, 13, at, Some(at), true);
                    }
                } else {
                    self.limitations.insert(format!(
                        "Regex capture source mapping unsupported in {}",
                        self.modules[m].uri
                    ));
                }
            }
            _ => {}
        }
    }
    fn block(&mut self, scope: usize, body: &[Stmt], receiver: Option<usize>) {
        let m = self.scopes[scope].module;
        for stmt in body {
            match &stmt.kind {
                StmtKind::Assign {
                    target, ty, value, ..
                } => {
                    let binding = match target {
                        AssignTarget::Name(name) => self.add(
                            scope,
                            name,
                            13,
                            stmt.span,
                            self.token_name(m, name, stmt.span, false),
                            true,
                        ),
                        AssignTarget::Pattern(p) => {
                            self.bind_pattern(scope, p);
                            None
                        }
                        AssignTarget::Expr(e) => {
                            self.expr(scope, e);
                            None
                        }
                    };
                    if let Some(ty) = ty {
                        self.ty(scope, ty, binding);
                    }
                    if let (Some(binding), ExprKind::Call { func, .. }) = (binding, &value.kind) {
                        self.symbols[binding].constructor = expr_path(func);
                    }
                    if let ExprKind::Inject { ty: injected, .. } = &value.kind {
                        if ty.is_none() {
                            self.ty(scope, injected, binding);
                            if let Some(binding) = binding {
                                self.symbols[binding].inferred_type = true;
                            }
                        } else {
                            self.expr(scope, value);
                        }
                    } else {
                        self.expr(scope, value);
                    }
                }
                StmtKind::Expr(e)
                | StmtKind::Yield(e)
                | StmtKind::Require(e)
                | StmtKind::Ensure(e)
                | StmtKind::Invariant(e)
                | StmtKind::Check(e) => self.expr(scope, e),
                StmtKind::Return(e) | StmtKind::Breakpoint { when: e } => {
                    if let Some(e) = e {
                        self.expr(scope, e);
                    }
                }
                StmtKind::Def(f) => {
                    self.function(scope, f, receiver);
                }
                StmtKind::Field(f) => self.field(scope, f),
                StmtKind::If { arms, else_ } => {
                    for (e, b) in arms {
                        self.expr(scope, e);
                        self.block(scope, b, receiver);
                    }
                    if let Some(b) = else_ {
                        self.block(scope, b, receiver);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.expr(scope, cond);
                    self.block(scope, body, receiver);
                }
                StmtKind::LoopUntil {
                    cond,
                    max_iters,
                    body,
                } => {
                    self.expr(scope, cond);
                    if let Some(e) = max_iters {
                        self.expr(scope, e);
                    }
                    self.block(scope, body, receiver);
                }
                StmtKind::For {
                    pattern,
                    iter,
                    body,
                } => {
                    self.expr(scope, iter);
                    self.bind_pattern(scope, pattern);
                    self.block(scope, body, receiver);
                }
                StmtKind::Match { scrutinee, arms } => {
                    self.expr(scope, scrutinee);
                    for arm in arms {
                        let child = self.child(scope, None, arm.span);
                        self.bind_pattern(child, &arm.pattern);
                        if let Some(e) = &arm.guard {
                            self.expr(child, e);
                        }
                        self.block(child, &arm.body, receiver);
                    }
                }
                StmtKind::With { head, body } => {
                    let child = if sema_runtime::check::with_shares_frame(head) {
                        scope
                    } else {
                        self.child(scope, None, stmt.span)
                    };
                    match head {
                        WithHead::Policy(e) => self.expr(scope, e),
                        WithHead::Bind { name, value } => {
                            self.expr(scope, value);
                            if name.len() == 1 {
                                self.add(
                                    child,
                                    &name[0],
                                    13,
                                    stmt.span,
                                    self.token_name(
                                        m,
                                        &name[0],
                                        span(stmt.span.start, value.span.start),
                                        false,
                                    ),
                                    false,
                                );
                            }
                        }
                        WithHead::Expr { value, as_ } => {
                            self.expr(scope, value);
                            if let Some(name) = as_ {
                                self.add(
                                    child,
                                    name,
                                    13,
                                    stmt.span,
                                    self.token_name(
                                        m,
                                        name,
                                        span(
                                            value.span.end,
                                            body.first()
                                                .map(|s| s.span.start)
                                                .unwrap_or(stmt.span.end),
                                        ),
                                        false,
                                    ),
                                    false,
                                );
                            }
                        }
                    }
                    self.block(child, body, receiver);
                }
                StmtKind::Expect {
                    head,
                    body,
                    excepts,
                } => {
                    let child = self.child(scope, None, stmt.span);
                    match head {
                        ExpectHead::Expr(e) => self.expr(scope, e),
                        ExpectHead::Bind { name, value } => {
                            self.expr(scope, value);
                            self.add(
                                child,
                                name,
                                13,
                                stmt.span,
                                self.token_name(
                                    m,
                                    name,
                                    span(stmt.span.start, value.span.start),
                                    false,
                                ),
                                false,
                            );
                        }
                    }
                    self.block(child, body, receiver);
                    for arm in excepts {
                        let nested = self.child(scope, None, arm.span);
                        if let Some(name) = &arm.as_ {
                            self.add(
                                nested,
                                name,
                                13,
                                arm.span,
                                self.token_name(m, name, arm.span, false),
                                false,
                            );
                        }
                        self.block(nested, &arm.body, receiver);
                    }
                }
                StmtKind::Emit { event, args } => {
                    if let Some(name) = event.last() {
                        if let Some(at) = self.token_name(m, name, stmt.span, false) {
                            self.reference(scope, event.clone(), at, None);
                        }
                    }
                    self.args(scope, args);
                }
                StmtKind::EquationBlock(items) => self.math_items(scope, items),
                StmtKind::Directive {
                    name,
                    args,
                    kwargs,
                    body,
                } => {
                    if name.as_str() == "source" {
                        let format = args.first().and_then(|e| {
                            if let ExprKind::Name(name) = &e.kind {
                                Some(name.as_str())
                            } else {
                                None
                            }
                        });
                        if matches!(format, Some("yaml" | "json" | "toml")) {
                            let path = args.get(1).and_then(|e| {
                                if let ExprKind::Lit(Lit::Str(s)) = &e.kind {
                                    Some(s.as_str())
                                } else {
                                    None
                                }
                            });
                            let optional = args
                                .iter()
                                .any(|e| matches!(&e.kind,ExprKind::Name(n) if n=="optional"))
                                || kwargs.iter().any(|(k, v)| {
                                    k == "optional"
                                        && matches!(v.kind, ExprKind::Lit(Lit::Bool(true)))
                                });
                            self.resource(m, stmt.span, "config-source", path, !optional);
                            if let Some(expression) = args.get(1) {
                                self.expr(scope, expression);
                            }
                        } else {
                            self.resources.push(json!({"uri":self.modules[m].uri,"range":self.modules[m].range(stmt.span),
                                "kind":if format==Some("env") {"config-environment"}else{"config-input"},
                                "status":if format==Some("env") {"external"}else{"dynamic"},"required":false,
                                "message":if format==Some("env") {"Environment inputs are not read during static analysis"}
                                    else{"Non-file configuration input depends on runtime arguments or values"}}));
                        }
                    } else if matches!(
                        name.as_str(),
                        "scope" | "supervise" | "text" | "check" | "ensure" | "require" | "capture"
                    ) {
                        for e in args {
                            self.expr(scope, e);
                        }
                        for (_, e) in kwargs {
                            self.expr(scope, e);
                        }
                    }
                    if !matches!(name.as_str(), "allow" | "deny" | "forbid" | "examples") {
                        if let Some(body) = body {
                            self.block(scope, body, receiver);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    fn args(&mut self, scope: usize, args: &CallArgs) {
        for e in &args.args {
            self.expr(scope, e);
        }
        for (_, e) in &args.kwargs {
            self.expr(scope, e);
        }
    }
    fn expr(&mut self, scope: usize, e: &Expr) {
        let m = self.scopes[scope].module;
        match &e.kind {
            ExprKind::Name(name) => {
                self.reference(scope, vec![name.clone()], e.span, None);
            }
            ExprKind::Attr { obj, name } => {
                self.expr(scope, obj);
                if let Some(path) = expr_path(e) {
                    if let Some(at) = self.token_name(m, name, span(obj.span.end, e.span.end), true)
                    {
                        self.reference(scope, path, at, None);
                    }
                }
            }
            ExprKind::Call { func, args } => {
                self.expr(scope, func);
                if let Some(path) = expr_path(func) {
                    if let Some(name) = path.last() {
                        if let Some(at) = self.token_name(m, name, func.span, true) {
                            let call = self.reference(scope, path.clone(), at, Some(e.span));
                            for (name, value) in &args.kwargs {
                                let tokens = self.modules[m]
                                    .tokens_in(span(func.span.end, value.span.start));
                                let at=tokens.windows(2).rev().find(|pair|
                                pair[0].span.start>=func.span.end && pair[1].span.end<=value.span.start
                                && matches!(&pair[0].tok,Tok::Ident(found) if found==name) && matches!(pair[1].tok,Tok::Assign))
                                .map(|pair|pair[0].span);
                                if let Some(at) = at {
                                    self.keywords.push(KeywordUse {
                                        call,
                                        name: name.clone(),
                                        span: at,
                                    });
                                } else {
                                    self.limitations.insert(format!(
                                        "Unmapped keyword label {name} in {}",
                                        self.modules[m].uri
                                    ));
                                }
                            }
                        }
                    }
                    if matches!(
                        path.join(".").as_str(),
                        "fs.read" | "fs.read_bytes" | "fs.open"
                    ) {
                        let path = args.args.first().and_then(|e| {
                            if let ExprKind::Lit(Lit::Str(s)) = &e.kind {
                                Some(s.as_str())
                            } else {
                                None
                            }
                        });
                        self.resource(m, e.span, "file-input", path, false);
                    }
                } else {
                    self.unresolved_at(m, func.span, "<call>", "dynamic callable expression");
                }
                self.args(scope, args);
            }
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Expr { expr, .. } = part {
                        self.expr(scope, expr);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                for item in items {
                    self.expr(scope, item);
                }
            }
            ExprKind::Dict(items) => {
                for (a, b) in items {
                    self.expr(scope, a);
                    self.expr(scope, b);
                }
            }
            ExprKind::Index { obj, index } | ExprKind::SemIndex { obj, query: index } => {
                self.expr(scope, obj);
                self.expr(scope, index);
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                self.expr(scope, obj);
                for e in [start, stop, step].into_iter().flatten() {
                    self.expr(scope, e);
                }
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::Spawn(expr)
            | ExprKind::Spread(expr)
            | ExprKind::ParallelComprehension(expr) => self.expr(scope, expr),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Tap {
                value: left,
                sink: right,
            } => {
                self.expr(scope, left);
                self.expr(scope, right);
            }
            ExprKind::Sim { left, right, with } => {
                self.expr(scope, left);
                self.expr(scope, right);
                for (_, e) in with {
                    self.expr(scope, e);
                }
            }
            ExprKind::Cond { then, cond, else_ } => {
                self.expr(scope, then);
                self.expr(scope, cond);
                self.expr(scope, else_);
            }
            ExprKind::Is {
                value, type_name, ..
            } => {
                self.expr(scope, value);
                let extent = span(value.span.end, e.span.end);
                let path: Vec<_> = self.modules[m]
                    .tokens_in(extent)
                    .iter()
                    .filter(|t| t.span.end <= extent.end)
                    .filter_map(|t| {
                        if let Tok::Ident(name) = &t.tok {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                    .collect();
                if path.last() == Some(type_name) {
                    if let Some(at) = self.token_name(m, type_name, extent, true) {
                        let u = self.reference(scope, path, at, None);
                        self.uses[u].type_reference = true;
                    }
                }
            }
            ExprKind::Lambda { params, body } => {
                let id = self.add(
                    scope,
                    &format!("<lambda:{}>", e.span.start),
                    12,
                    e.span,
                    Some(span(e.span.start, body.span.start)),
                    false,
                );
                let child = self.child(scope, id, e.span);
                self.params(child, params);
                self.expr(child, body);
            }
            ExprKind::Comprehension {
                key,
                value,
                pattern,
                iter,
                cond,
                ..
            } => {
                self.expr(scope, iter);
                let child = self.child(scope, None, e.span);
                self.bind_pattern(child, pattern);
                self.expr(child, key);
                if let Some(e) = value {
                    self.expr(child, e);
                }
                if let Some(e) = cond {
                    self.expr(child, e);
                }
            }
            ExprKind::Parallel {
                iterable,
                init,
                lambda,
                opts,
                ..
            } => {
                self.expr(scope, iterable);
                if let Some(e) = init {
                    self.expr(scope, e);
                }
                self.expr(scope, lambda);
                for (_, e) in opts {
                    self.expr(scope, e);
                }
            }
            ExprKind::Validate { value, body } => {
                self.expr(scope, value);
                self.block(scope, body, None);
            }
            ExprKind::Semantics(args) => self.args(scope, args),
            ExprKind::Inject { ty, .. } => self.ty(scope, ty, None),
            _ => {}
        }
    }
    fn math_items(&mut self, scope: usize, items: &[EqItem]) {
        let m = self.scopes[scope].module;
        for item in items {
            match &item.kind {
                EqItemKind::Define { name, params, expr } => {
                    let id = self.add(
                        scope,
                        name,
                        if params.is_some() { 12 } else { 13 },
                        item.span,
                        self.token_name(m, name, span(item.span.start, expr.span.start), false),
                        true,
                    );
                    if let Some(params) = params {
                        let child = self.child(scope, id, item.span);
                        self.params(child, params);
                        self.math(child, expr);
                    } else {
                        self.math(scope, expr);
                    }
                }
                EqItemKind::Return(e) | EqItemKind::Expr(e) => self.math(scope, e),
            }
        }
    }
    fn binder(&mut self, scope: usize, b: &Binder, extent: Span) -> usize {
        self.math(scope, &b.domain);
        let child = self.child(scope, None, extent);
        let m = self.scopes[scope].module;
        self.add(
            child,
            &b.var,
            13,
            b.span,
            self.token_name(m, &b.var, span(b.span.start, b.domain.span.start), false),
            false,
        );
        child
    }
    fn math(&mut self, scope: usize, e: &MathExpr) {
        let m = self.scopes[scope].module;
        match &e.kind {
            MathKind::Name(name) => {
                self.reference(scope, vec![name.clone()], e.span, None);
            }
            MathKind::Attr { obj, name } => {
                self.math(scope, obj);
                if let Some(path) = math_path(e) {
                    if let Some(at) = self.token_name(m, name, span(obj.span.end, e.span.end), true)
                    {
                        self.reference(scope, path, at, None);
                    }
                }
            }
            MathKind::Call { func, args } => {
                self.math(scope, func);
                if let Some(path) = math_path(func) {
                    if let Some(name) = path.last() {
                        if let Some(at) = self.token_name(m, name, func.span, true) {
                            self.reference(scope, path, at, Some(e.span));
                        }
                    }
                }
                for e in args {
                    self.math(scope, e);
                }
            }
            MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
                for e in items {
                    self.math(scope, e);
                }
            }
            MathKind::Index { obj, index }
            | MathKind::Binary {
                left: obj,
                right: index,
                ..
            }
            | MathKind::Range { lo: obj, hi: index }
            | MathKind::Interval { lo: obj, hi: index }
            | MathKind::Inner(obj, index) => {
                self.math(scope, obj);
                self.math(scope, index);
            }
            MathKind::Unary { expr, .. }
            | MathKind::Abs(expr)
            | MathKind::Transpose(expr)
            | MathKind::Factorial(expr) => self.math(scope, expr),
            MathKind::Norm { expr, p } => {
                self.math(scope, expr);
                if let Some(p) = p {
                    self.math(scope, p);
                }
            }
            MathKind::SetBuilder { binder, pred }
            | MathKind::Quant { binder, pred, .. }
            | MathKind::BigOp {
                binder, body: pred, ..
            } => {
                let child = self.binder(scope, binder, e.span);
                self.math(child, pred);
            }
            MathKind::Opt {
                binder,
                body,
                constraints,
                ..
            } => {
                let child = binder
                    .as_ref()
                    .map(|b| self.binder(scope, b, e.span))
                    .unwrap_or(scope);
                self.math(child, body);
                for e in constraints {
                    self.math(child, e);
                }
            }
            MathKind::Integral { var, lo, hi, body } => {
                self.math(scope, lo);
                self.math(scope, hi);
                let child = self.child(scope, None, e.span);
                self.add(
                    child,
                    var,
                    13,
                    e.span,
                    self.token_name(m, var, span(body.span.end, e.span.end), true),
                    false,
                );
                self.math(child, body);
            }
            MathKind::Limit { var, to, body } => {
                self.math(scope, to);
                let child = self.child(scope, None, e.span);
                self.add(
                    child,
                    var,
                    13,
                    e.span,
                    self.token_name(m, var, span(e.span.start, to.span.start), false),
                    false,
                );
                self.math(child, body);
            }
            MathKind::Diff { op, target } => {
                self.math(scope, target);
                if let DiffKind::Partial(name) | DiffKind::Deriv(name) = op {
                    if let Some(at) = self.token_name(m, name, e.span, true) {
                        self.reference(scope, vec![name.clone()], at, None);
                    }
                }
            }
            _ => {}
        }
    }
    fn resource(&mut self, m: usize, at: Span, kind: &str, path: Option<&str>, required: bool) {
        let status = match path {
            None => "dynamic",
            Some(path)
                if Path::new(path).is_absolute()
                    || path.contains("://")
                    || Path::new(path)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)) =>
            {
                "external"
            }
            Some(path) => {
                if self.root.join(path).exists() {
                    "present"
                } else {
                    "missing"
                }
            }
        };
        let message=match status {"missing" if required=>"Required declared source is absent", "missing"=>"Not present at analysis time; optional or runtime-produced input is not a guaranteed runtime error", "dynamic"=>"Resource path depends on runtime values", "external"=>"External resource is not inspected", _=>"Declared resource is present"};
        let location = self.modules[m].range(at);
        let mut resource = json!({"uri":self.modules[m].uri,"range":location,"kind":kind,"status":status,"required":required,"message":message});
        if let Some(path) = path {
            resource["path"] = json!(path);
        }
        self.resources.push(resource);
        if status == "missing" && (required || kind == "file-input") {
            self.diagnostics.push(json!({"uri":self.modules[m].uri,"range":location,"severity":if required {1}else{2},"code":"resource-missing","message":format!("{message}: {}",path.unwrap_or(""))}));
        }
    }
    fn unresolved_at(&mut self, m: usize, at: Span, name: &str, reason: &str) {
        self.unresolved.push(json!({"uri":self.modules[m].uri,"range":self.modules[m].range(at),"name":name,"reason":reason}));
    }
}
fn expr_path(e: &Expr) -> Option<Vec<String>> {
    match &e.kind {
        ExprKind::Name(n) => Some(vec![n.clone()]),
        ExprKind::Attr { obj, name } => {
            let mut p = expr_path(obj)?;
            p.push(name.clone());
            Some(p)
        }
        _ => None,
    }
}
fn math_path(e: &MathExpr) -> Option<Vec<String>> {
    match &e.kind {
        MathKind::Name(n) => Some(vec![n.clone()]),
        MathKind::Attr { obj, name } => {
            let mut p = math_path(obj)?;
            p.push(name.clone());
            Some(p)
        }
        _ => None,
    }
}
fn type_path(t: &Type) -> Option<Vec<String>> {
    if let TypeKind::Named { path, .. } = &t.kind {
        Some(path.clone())
    } else {
        None
    }
}

impl Snapshot {
    fn native_sources(&mut self) {
        use sema_runtime::native_registry::MemberKind;
        let mut wanted = BTreeSet::new();
        for usage in &self.uses {
            if let Some(name) = usage.path.last() {
                if !wanted.contains(name) {
                    wanted.insert(name.clone());
                }
            }
        }
        for module in &self.modules {
            if module.source.kind == "stdlib" {
                if let Some(ast) = module.source.module.as_deref() {
                    wanted.extend(
                        sema_runtime::check::embedded_native_exports(&module.source.name, ast)
                            .into_keys(),
                    );
                }
            }
        }
        let mut groups = BTreeMap::<String, Vec<_>>::new();
        for signature in native_rows() {
            groups
                .entry(signature.module.label().into())
                .or_default()
                .push(signature);
        }
        for name in sema_runtime::loader::native_module_names() {
            groups.entry(name.into()).or_default();
        }
        for (name, signatures) in groups {
            let m = self.modules.len();
            let mut positions = Vec::new();
            let text = render_native_source(signatures.iter().copied(), |_, extent, selection| {
                positions.push((extent, selection))
            });
            let extent = span(0, text.len() as u32);
            let scope = self.scope(None, m, None, extent);
            let map = SourceMap::new(&text);
            let module_name = format!("native/{name}");
            let uri = virtual_uri("native", &name, &self.project_key);
            let id = module_identity(&self.project, &module_name, &uri);
            self.modules.push(ModuleData {
                source: StaticSource {
                    name: module_name,
                    path: None,
                    kind: "native",
                    text: text.into(),
                    module: None,
                    tokens: Default::default(),
                    error: None,
                },
                map,
                source_hash: Default::default(),
                uri,
                id,
                tokens: Default::default(),
                scope,
                public: signatures.iter().map(|s| s.name.to_owned()).collect(),
            });
            for (signature, (extent, selection)) in signatures.into_iter().zip(positions) {
                if !wanted.contains(signature.name) {
                    continue;
                }
                if let Some(id) = self.add(
                    scope,
                    signature.name,
                    if signature.kind == MemberKind::Constant {
                        14
                    } else {
                        12
                    },
                    extent,
                    Some(selection),
                    false,
                ) {
                    let symbol = &mut self.symbols[id];
                    symbol.signature = Some(signature.signature());
                    symbol.documentation = Some(signature.doc.into());
                    symbol.declared = Some(signature.effects.iter().map(|s| (*s).into()).collect());
                    symbol.inferred = symbol.declared.clone();
                    symbol.public = true;
                    symbol.parameters = signature
                        .params
                        .iter()
                        .map(|(name, _)| (*name).to_owned())
                        .collect();
                }
            }
        }
        let names = sema_runtime::check::builtin_type_names();
        let m = self.modules.len();
        let text = names.join("\n") + "\n";
        let scope = self.scope(None, m, None, span(0, text.len() as u32));
        let map = SourceMap::new(&text);
        let uri = virtual_uri("native", "types", &self.project_key);
        let id = module_identity(&self.project, "native/types", &uri);
        self.modules.push(ModuleData {
            source: StaticSource {
                name: "native/types".into(),
                path: None,
                kind: "native",
                text: text.into(),
                module: None,
                tokens: Default::default(),
                error: None,
            },
            map,
            source_hash: Default::default(),
            uri,
            id,
            tokens: Default::default(),
            scope,
            public: names.iter().map(|name| (*name).to_owned()).collect(),
        });
        let mut start = 0;
        for name in names {
            let extent = span(start, start + name.len() as u32);
            if wanted.contains(*name) {
                if let Some(id) = self.add(scope, name, 23, extent, Some(extent), false) {
                    self.symbols[id].documentation =
                        Some("Built-in type from the compiler type registry.".into());
                    self.symbols[id].public = true;
                }
            }
            start = extent.end + 1;
        }
    }
    fn embedded_native_exports(&mut self) {
        for module in 0..self.modules.len() {
            let source = &self.modules[module].source;
            if source.kind != "stdlib" {
                continue;
            }
            let Some(ast) = source.module.as_deref() else {
                continue;
            };
            let exports = sema_runtime::check::embedded_native_exports(&source.name, ast);
            let Some(native) = self
                .modules
                .iter()
                .position(|m| m.source.name == format!("native/{}", source.name))
            else {
                continue;
            };
            for name in exports.keys() {
                let target = self.scopes[self.modules[native].scope]
                    .bindings
                    .get(name)
                    .cloned();
                if let Some(target) = target {
                    self.scopes[self.modules[module].scope]
                        .bindings
                        .insert(name.clone(), target);
                    self.modules[module].public.insert(name.clone());
                }
            }
        }
    }

    pub fn native_completion(
        &self,
        uri: &str,
        source: &str,
        syntax: &Module,
        offset: u32,
        name: &str,
    ) -> Option<Vec<sema_runtime::MemberCompletion>> {
        let current = self.modules.iter().find(|module| module.uri == uri)?;
        // A trailing dot may have prevented the catalog from discovering imports.
        // Re-admit the repaired overlay through the real loader, including installed
        // shadows; never infer embedded origin merely from an import spelling.
        if current.source.module.is_none() {
            let mut overlays: BTreeMap<_, _> = self
                .modules
                .iter()
                .filter_map(|module| {
                    Some((module.source.path.clone()?, module.source.text.to_string()))
                })
                .collect();
            overlays.insert(current.source.path.clone()?, source.to_string());
            let catalog = sema_runtime::loader::static_catalog(
                &self.root,
                &overlays,
                &mut Default::default(),
            )
            .ok()?;
            return sema_runtime::check::native_completion(
                &catalog.package,
                &catalog.aliases,
                catalog.sources.iter(),
                &current.source.name,
                syntax,
                offset,
                name,
            );
        }
        sema_runtime::check::native_completion(
            &self.package,
            &self.aliases,
            self.modules.iter().map(|module| &module.source),
            &current.source.name,
            syntax,
            offset,
            name,
        )
    }

    fn module_named(&self, name: &str) -> Option<usize> {
        self.modules
            .iter()
            .position(|m| m.source.name == name)
            .or_else(|| {
                self.modules
                    .iter()
                    .position(|m| m.source.name == format!("native/{name}"))
            })
    }
    fn link_imports(&mut self) {
        let imports = std::mem::take(&mut self.imports);
        let mut pending = Vec::new();
        for import in imports {
            let m = import.module;
            let scope = self.modules[m].scope;
            let name =
                sema_runtime::loader::import_identity(&import.path, &self.package, &self.aliases);
            let target = if import.foreign {
                None
            } else {
                self.modules
                    .iter()
                    .position(|m| m.source.name == name && m.source.kind != "native")
                    .or_else(|| {
                        sema_runtime::loader::native_import(&import.path, import.names.is_some())
                            .then(|| self.module_named(&format!("native/{}", import.path[0])))
                            .flatten()
                    })
            };
            let token_spans: Vec<_> = self.modules[m]
                .tokens_in(import.span)
                .iter()
                .filter(|t| t.span.end <= import.span.end)
                .filter_map(|t| {
                    if let Tok::Ident(n) = &t.tok {
                        Some((n.clone(), t.span))
                    } else {
                        None
                    }
                })
                .collect();
            let mut cursor = 0;
            for part in &import.path {
                if let Some(at) = token_spans[cursor..].iter().position(|(n, _)| n == part) {
                    cursor += at + 1;
                }
            }
            let module_span = cursor
                .checked_sub(1)
                .and_then(|i| token_spans.get(i))
                .map(|(_, s)| *s)
                .unwrap_or(import.span);
            let mut resource = json!({"uri":self.modules[m].uri,"range":self.modules[m].range(module_span),
                "kind":"module-source","status":if target.is_some(){"present"}else if import.foreign{"external"}else{"missing"},
                "required":!import.foreign,"message":format!("Import '{}': {}",import.path.join("."),
                    if target.is_some(){"target available in the static catalog"}else if import.foreign{"foreign module is not executed or fetched"}else{"target absent from the bounded catalog"})});
            if let Some(path) = target.and_then(|target| self.modules[target].source.path.as_ref())
            {
                if let Ok(relative) = path.strip_prefix(&self.root) {
                    resource["path"] = json!(relative.to_string_lossy());
                }
            }
            self.resources.push(resource);
            if let Some(target) = target {
                self.edges.push(json!({"kind":"imports","source":self.modules[m].id,"target":self.modules[target].id,
                    "uri":self.modules[m].uri,"range":self.modules[m].range(module_span)}));
                let u = self.reference(scope, import.path.clone(), module_span, None);
                self.uses[u].target = Some(Target::Module(target));
            } else {
                self.unresolved_at(
                    m,
                    module_span,
                    &import.path.join("."),
                    if import.foreign {
                        "foreign membrane has no static SEMA source"
                    } else {
                        "module is not in the bounded installed/project/stdlib catalog"
                    },
                );
                if !import.foreign {
                    self.complete = false;
                }
            }
            match import.names {
                Some(names) => {
                    for (name, alias) in names {
                        let original = token_spans[cursor..]
                            .iter()
                            .position(|(n, _)| n == &name)
                            .map(|i| {
                                cursor += i + 1;
                                token_spans[cursor - 1].1
                            });
                        let selection = if let Some(alias) = &alias {
                            token_spans[cursor..]
                                .iter()
                                .position(|(n, _)| n == alias)
                                .map(|i| {
                                    cursor += i + 1;
                                    token_spans[cursor - 1].1
                                })
                        } else {
                            original
                        };
                        let local = alias.as_ref().unwrap_or(&name);
                        if let Some(id) = self.add(scope, local, 3, import.span, selection, false) {
                            pending.push((id, target, name, original));
                        }
                    }
                }
                None => {
                    let local = import.alias.as_ref().or(import.path.last());
                    if let Some(local) = local {
                        let selection = if import.alias.is_some() {
                            self.token_name(m, local, import.span, true)
                        } else {
                            Some(module_span)
                        };
                        if let Some(id) = self.add(scope, local, 3, import.span, selection, false) {
                            self.symbols[id].target = target.map(Target::Module);
                        }
                    }
                }
            }
        }
        for _ in 0..pending.len().saturating_add(1) {
            let mut changed = false;
            for (id, target, name, _) in &pending {
                if self.symbols[*id].target.is_some() {
                    continue;
                }
                if let Some(target) = target.and_then(|m| self.export(m, name, 0)) {
                    self.symbols[*id].target = Some(target);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (id, target, name, original) in pending {
            let m = self.symbols[id].module;
            if let Some(at) = original {
                let u = self.reference(self.symbols[id].scope, vec![name.clone()], at, None);
                self.uses[u].target = self.symbols[id].target;
                self.uses[u].binding = None;
                if self.symbols[id].target.is_none() {
                    self.uses[u].path.clear();
                    self.unresolved_at(
                        m,
                        at,
                        &name,
                        if target.is_some() {
                            "missing, private or cyclic export"
                        } else {
                            "unresolved import provider"
                        },
                    );
                }
            }
        }
    }
    fn canonical(&self, target: Target, depth: usize) -> Option<Target> {
        if depth > 64 {
            return None;
        }
        match target {
            Target::Symbol(id) => {
                let symbol = &self.symbols[id];
                if self.scopes[symbol.scope]
                    .bindings
                    .get(&symbol.name)
                    .is_some_and(|v| v.len() != 1)
                {
                    return None;
                }
                if let Some(target) = symbol.target {
                    self.canonical(target, depth + 1)
                } else if symbol.kind == 3 {
                    None
                } else {
                    Some(target)
                }
            }
            _ => Some(target),
        }
    }
    fn export(&self, module: usize, name: &str, depth: usize) -> Option<Target> {
        if depth > 64 {
            return None;
        }
        let m = &self.modules[module];
        if m.public.contains(name) {
            if let Some(ids) = self.scopes[m.scope].bindings.get(name) {
                if let [id] = ids.as_slice() {
                    return self.canonical(Target::Symbol(*id), depth + 1);
                }
            }
        }
        None
    }
    fn lookup(&self, mut scope: usize, name: &str) -> Option<usize> {
        loop {
            if let Some(ids) = self.scopes[scope].bindings.get(name) {
                return if let [id] = ids.as_slice() {
                    Some(*id)
                } else {
                    None
                };
            }
            let Some(parent) = self.scopes[scope].parent else {
                break;
            };
            scope = parent;
        }
        let builtin = self.module_named("native/builtins")?;
        self.scopes[self.modules[builtin].scope]
            .bindings
            .get(name)
            .and_then(|v| {
                if let [id] = v.as_slice() {
                    Some(*id)
                } else {
                    None
                }
            })
    }
    fn resolve_type(&self, scope: usize, path: &[String], depth: usize) -> Option<Target> {
        if let Some(target) = self.resolve_path(scope, path, depth) {
            if matches!(target,Target::Symbol(id) if matches!(self.symbols[id].kind,23|10|11|26)) {
                return Some(target);
            }
        }
        if let [name] = path {
            let module = self.module_named("native/types")?;
            return self.export(module, name, 0);
        }
        None
    }
    fn nominal(&self, id: usize, depth: usize) -> Option<usize> {
        if depth > 32 {
            return None;
        }
        let symbol = &self.symbols[id];
        if symbol.ambiguous
            && (symbol.inferred_type || symbol.ty.is_none() || !matches!(symbol.kind, 13 | 8))
        {
            return None;
        }
        if matches!(symbol.kind, 23 | 10 | 11) && symbol.ty.is_none() {
            return Some(id);
        }
        if let Some(receiver) = symbol.receiver {
            return self.nominal(receiver, depth + 1);
        }
        if let Some(path) = &symbol.ty {
            if let Some(Target::Symbol(t)) = self.resolve_type(symbol.scope, path, depth + 1) {
                if t != id && matches!(self.symbols[t].kind, 23 | 10 | 11) {
                    return self.nominal(t, depth + 1);
                }
            }
        }
        if let Some(path) = &symbol.constructor {
            if let Some(Target::Symbol(t)) = self.resolve_path(symbol.scope, path, depth + 1) {
                if t != id {
                    return self.nominal(t, depth + 1);
                }
            }
        }
        None
    }
    fn member(&self, target: Target, name: &str, depth: usize) -> Option<Target> {
        if depth > 32 {
            return None;
        }
        match target {
            Target::Module(m) => self.export(m, name, depth + 1),
            Target::Symbol(id) => {
                let nominal = self.nominal(id, depth + 1)?;
                let mut candidates = Vec::new();
                for (index, symbol) in self.symbols.iter().enumerate() {
                    if symbol.name != name {
                        continue;
                    }
                    if symbol.owner == Some(nominal)
                        || symbol.owner.is_some_and(|owner| {
                            self.symbols[owner].name.starts_with("impl ")
                                && self.nominal(owner, depth + 1) == Some(nominal)
                        })
                    {
                        candidates.push(index);
                    }
                }
                if let [id] = candidates.as_slice() {
                    Some(Target::Symbol(*id))
                } else {
                    None
                }
            }
        }
    }
    /// Implicit receivers have no declaration/rename span. A real lexical
    /// binding (including an ambiguous one) always shadows the receiver.
    fn implicit_receiver(&self, mut scope: usize) -> Option<usize> {
        loop {
            if self.scopes[scope].bindings.contains_key("self") {
                return None;
            }
            if let Some(receiver) = self.scopes[scope].implicit_receiver {
                return Some(receiver);
            }
            scope = self.scopes[scope].parent?;
        }
    }
    fn resolve_path(&self, scope: usize, path: &[String], depth: usize) -> Option<Target> {
        if depth > 32 {
            return None;
        }
        let (head, tail) = path.split_first()?;
        let mut target = if head == "self" && self.implicit_receiver(scope).is_some() {
            Target::Symbol(self.implicit_receiver(scope)?)
        } else if let Some(id) = self.lookup(scope, head) {
            self.canonical(Target::Symbol(id), 0)?
        } else {
            // An existing ambiguous lexical binding must not fall through
            // to an ambient namespace with the same spelling.
            let mut s = Some(scope);
            while let Some(at) = s {
                if self.scopes[at].bindings.contains_key(head) {
                    return None;
                }
                s = self.scopes[at].parent;
            }
            if !sema_runtime::loader::ambient_namespace(head) {
                return None;
            }
            Target::Module(self.module_named(&format!("native/{head}"))?)
        };
        for segment in tail {
            target = self.member(target, segment, depth + 1)?;
        }
        Some(target)
    }
    fn resolve_uses(&mut self) {
        for i in 0..self.uses.len() {
            if !self.uses[i].declaration && self.uses[i].target.is_none() {
                let u = &self.uses[i];
                if u.path.len() == 1
                    && u.path[0] == "self"
                    && self.implicit_receiver(u.scope).is_some()
                {
                    continue;
                }
                let target = if u.type_reference {
                    self.resolve_type(u.scope, &u.path, 0)
                } else {
                    self.resolve_path(u.scope, &u.path, 0)
                };
                let binding = u.path.first().and_then(|n| self.lookup(u.scope, n));
                self.uses[i].target = target;
                if self.uses[i].binding.is_none() {
                    self.uses[i].binding = binding;
                }
            }
        }
        for keyword in std::mem::take(&mut self.keywords) {
            let call = &self.uses[keyword.call];
            let Some(Target::Symbol(callee)) =
                call.target.and_then(|target| self.canonical(target, 0))
            else {
                continue;
            };
            let Some(parameter) = self.symbols.iter().position(|symbol| {
                symbol.owner == Some(callee)
                    && symbol.name == keyword.name
                    && (symbol.parameter || symbol.kind == 8)
            }) else {
                continue;
            };
            self.uses.push(Use {
                module: call.module,
                scope: call.scope,
                span: keyword.span,
                path: vec![keyword.name],
                owner: call.owner,
                call: None,
                type_of: None,
                type_reference: false,
                implementation: None,
                target: Some(Target::Symbol(parameter)),
                binding: Some(parameter),
                declaration: false,
                read: false,
            });
        }
        for i in 0..self.uses.len() {
            let u = self.uses[i].clone();
            if u.declaration {
                continue;
            }
            if u.path.len() == 1 && u.path[0] == "self" && self.implicit_receiver(u.scope).is_some()
            {
                continue;
            }
            if let Some(target) = u.target {
                if u.call.is_some()
                    && !matches!(target,Target::Symbol(id) if matches!(self.symbols[id].kind,6|12|23|10|22))
                {
                    self.unresolved_at(
                        u.module,
                        u.span,
                        &u.path.join("."),
                        "function-valued or dynamic call target; no exact callee edge",
                    );
                    self.uses[i].call = None;
                    continue;
                }
                let target_id = match target {
                    Target::Symbol(id) => self.symbols[id].id.clone(),
                    Target::Module(m) => self.modules[m].id.clone(),
                };
                let source = u
                    .owner
                    .map(|id| self.symbols[id].id.clone())
                    .unwrap_or_else(|| self.modules[u.module].id.clone());
                self.edges.push(json!({"kind":if u.call.is_some(){"calls"}else{"references"},"source":source,"target":target_id,
                    "uri":self.modules[u.module].uri,"range":self.modules[u.module].range(u.span)}));
                if let Some(symbol) = u.type_of {
                    self.edges.push(
                        json!({"kind":"type_of","source":self.symbols[symbol].id,"target":target_id,
                    "uri":self.modules[u.module].uri,"range":self.modules[u.module].range(u.span)}),
                    );
                }
                if let Some(symbol) = u.implementation {
                    self.edges.push(json!({"kind":"implements","source":self.symbols[symbol].id,"target":target_id,
                    "uri":self.modules[u.module].uri,"range":self.modules[u.module].range(u.span)}));
                }
            } else {
                self.unresolved_at(
                    u.module,
                    u.span,
                    &u.path.join("."),
                    if u.call.is_some() {
                        "dynamic or unresolved call target"
                    } else {
                        "no unique static binding"
                    },
                );
            }
        }
        for symbol in &self.symbols {
            let source = symbol
                .owner
                .map(|id| &self.symbols[id].id)
                .unwrap_or(&self.modules[symbol.module].id);
            self.edges.push(json!({"kind":"contains","source":source,"target":symbol.id,"uri":self.modules[symbol.module].uri,
                "range":self.modules[symbol.module].range(symbol.selection)}));
        }
        self.edges.sort_by_cached_key(Value::to_string);
        self.edges.dedup();
        self.unresolved.sort_by_cached_key(Value::to_string);
        self.unresolved.dedup();
    }
    fn symbol_json(&self, id: usize) -> Value {
        let s = &self.symbols[id];
        let m = &self.modules[s.module];
        let mut out = json!({"id":s.id,"module":m.id,"name":s.name,"kind":s.kind,"uri":m.uri,
            "range":m.range(s.span),"selectionRange":m.range(s.selection),
            "visibility":if s.public{"public"}else{"private"},"sourceKind":m.source.kind,
            "effectStatus":if s.inferred.is_some(){"known"}else{"unknown"}});
        if let Some(owner) = s.owner {
            out["container"] = json!(self.symbols[owner].id);
        }
        if let Some(signature) = &s.signature {
            out["signature"] = json!(signature);
        }
        if let Some(doc) = &s.documentation {
            out["documentation"] = json!(doc);
        }
        if let Some(row) = &s.declared {
            out["declaredEffects"] = json!(row);
        }
        if let Some(row) = &s.inferred {
            out["inferredEffects"] = json!(row);
        }
        out
    }
    pub fn graph(&self) -> Value {
        let mut symbols = (0..self.symbols.len())
            .map(|id| self.symbol_json(id))
            .collect::<Vec<_>>();
        symbols.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let mut diagnostics = self.diagnostics.clone();
        diagnostics.sort_by_cached_key(Value::to_string);
        diagnostics.dedup();
        let mut modules=self.modules.iter().map(|m|json!({"id":m.id,"project":self.project,"name":m.source.name,"uri":m.uri,"sourceKind":m.source.kind,
            "indexed":if m.source.kind=="native" {!self.scopes[m.scope].bindings.is_empty()}else{m.source.module.is_some()}})).collect::<Vec<_>>();
        for (name, path, kind) in &self.available {
            if self.modules.iter().any(|m| m.source.name == *name) {
                continue;
            }
            let uri = path
                .as_deref()
                .map(file_uri)
                .unwrap_or_else(|| virtual_uri("stdlib", name, &self.project_key));
            modules.push(json!({"id":module_identity(&self.project,name,&uri),"project":self.project,"name":name,
                "uri":uri,"sourceKind":kind,"indexed":false}));
        }
        modules.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        json!({"schema":"sema.project-graph/v1","projects":[{"id":self.project,"uri":self.project,"name":self.package,"lintSettings":lint_settings(&self.lint_options)}],
            "modules":modules,
            "symbols":symbols,"edges":self.edges,"unresolved":self.unresolved,"diagnostics":diagnostics,
            "lintDiagnostics":self.lint_records.iter().map(|(module,finding)|self.lint_json(*module,finding)).collect::<Vec<_>>(),"lintRules":lint_rules()["rules"],
            "resources":self.resources,"complete":self.complete,"limitations":self.limitations,"generation":self.generation})
    }
    pub fn source(&self, uri: &str) -> Option<&str> {
        self.modules
            .iter()
            .find(|m| m.uri == uri)
            .map(|m| m.source.text.as_ref())
            .or_else(|| {
                (virtual_project(uri).as_deref() == Some(self.project_key.as_str()))
                    .then(|| embedded_uri_source(uri))
                    .flatten()
            })
    }

    pub fn config_sources(&self) -> std::collections::HashMap<String, PathBuf> {
        let mut out = std::collections::HashMap::new();
        for module in &self.modules {
            if let Some(ast) = &module.source.module {
                for decl in &ast.decls {
                    if let DeclKind::Suite(suite) = &decl.kind {
                        if suite.kw == SuiteKind::Config {
                            if let Some(path) = super::config_source_path(&suite.body) {
                                out.insert(suite.name.clone(), self.root.join(path));
                            }
                        }
                    }
                }
            }
        }
        out
    }
    fn at(&self, params: &Value) -> Option<&Use> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let m = self.modules.iter().position(|m| m.uri == uri)?;
        let offset = offset(&self.modules[m].source.text, &params["position"]);
        self.uses
            .iter()
            .filter(|u| u.module == m && covers(u.span, offset))
            .min_by_key(|u| (u.span.end - u.span.start, !u.declaration))
    }
    fn location(&self, target: Target) -> Value {
        match target {
            Target::Symbol(id) => {
                let s = &self.symbols[id];
                let m = &self.modules[s.module];
                json!({"uri":m.uri,"range":m.range(s.selection)})
            }
            Target::Module(m) => {
                json!({"uri":self.modules[m].uri,"range":self.modules[m].range(span(0,0))})
            }
        }
    }
    pub fn definition(&self, params: &Value) -> Value {
        self.at(params)
            .and_then(|u| u.target)
            .and_then(|t| self.canonical(t, 0))
            .map(|t| json!([self.location(t)]))
            .unwrap_or(json!([]))
    }
    pub fn references(&self, params: &Value, highlight: bool) -> Value {
        let Some(selected) = self.at(params) else {
            return json!([]);
        };
        let Some(target) = selected.target.and_then(|t| self.canonical(t, 0)) else {
            return json!([]);
        };
        let include = params["context"]["includeDeclaration"]
            .as_bool()
            .unwrap_or(highlight);
        let mut locations = Vec::new();
        for u in &self.uses {
            if (u.declaration && !include) || (highlight && u.module != selected.module) {
                continue;
            }
            if u.target.and_then(|t| self.canonical(t, 0)) == Some(target) {
                let range = self.modules[u.module].range(u.span);
                locations.push(if highlight {
                    json!({"range":range,"kind":if u.declaration{3}else{2}})
                } else {
                    json!({"uri":self.modules[u.module].uri,"range":range})
                });
            }
        }
        locations.sort_by_cached_key(Value::to_string);
        locations.dedup();
        json!(locations)
    }
    pub fn type_definition(&self, params: &Value) -> Value {
        let target = self
            .at(params)
            .and_then(|u| u.target)
            .and_then(|t| self.canonical(t, 0));
        if let Some(Target::Symbol(id)) = target {
            if let Some(ty) = self.nominal(id, 0) {
                return json!([self.location(Target::Symbol(ty))]);
            }
        }
        json!([])
    }
    pub fn implementation(&self, params: &Value) -> Value {
        let Some(Target::Symbol(id)) = self
            .at(params)
            .and_then(|u| u.target)
            .and_then(|t| self.canonical(t, 0))
        else {
            return json!([]);
        };
        let mut out = Vec::new();
        for edge in &self.edges {
            if edge["kind"] == "implements" && edge["target"] == self.symbols[id].id {
                if let Some(index) = self
                    .symbols
                    .iter()
                    .position(|s| Some(s.id.as_str()) == edge["source"].as_str())
                {
                    out.push(self.location(Target::Symbol(index)));
                }
            }
        }
        // Interface method selection maps only to implementations of that exact
        // trait/type identity, never every same-spelled method in the project.
        if let Some(owner) = self.symbols[id].owner {
            for edge in &self.edges {
                if edge["kind"] == "implements" && edge["target"] == self.symbols[owner].id {
                    if let Some(container) = self
                        .symbols
                        .iter()
                        .position(|s| Some(s.id.as_str()) == edge["source"].as_str())
                    {
                        for (index, symbol) in self.symbols.iter().enumerate() {
                            if symbol.owner == Some(container)
                                && symbol.name == self.symbols[id].name
                            {
                                out.push(self.location(Target::Symbol(index)));
                            }
                        }
                    }
                }
            }
        }
        out.sort_by_cached_key(Value::to_string);
        out.dedup();
        json!(out)
    }
    fn hierarchy_item(&self, id: usize) -> Value {
        let s = &self.symbols[id];
        let m = &self.modules[s.module];
        let mut item = json!({"name":s.name,"kind":s.kind,"uri":m.uri,"range":m.range(s.span),
            "selectionRange":m.range(s.selection),"data":{"id":s.id,"project":self.project}});
        if let Some(detail) = &s.signature {
            item["detail"] = json!(detail);
        }
        item
    }
    pub fn prepare_hierarchy(&self, params: &Value) -> Value {
        if let Some(Target::Symbol(id)) = self
            .at(params)
            .and_then(|u| u.target)
            .and_then(|t| self.canonical(t, 0))
        {
            if matches!(self.symbols[id].kind, 6 | 12) {
                return json!([self.hierarchy_item(id)]);
            }
        }
        json!([])
    }
    pub fn hierarchy(&self, params: &Value, incoming: bool) -> Value {
        let Some(id) = params["item"]["data"]["id"]
            .as_str()
            .and_then(|id| self.symbols.iter().position(|s| s.id == id))
        else {
            return json!([]);
        };
        let mut groups = BTreeMap::<usize, Vec<Value>>::new();
        for u in &self.uses {
            if u.call.is_none() {
                continue;
            }
            let Some(Target::Symbol(target)) = u.target.and_then(|t| self.canonical(t, 0)) else {
                continue;
            };
            let Some(owner) = u.owner else {
                continue;
            };
            if incoming && target == id {
                groups
                    .entry(owner)
                    .or_default()
                    .push(self.modules[u.module].range(u.span));
            }
            if !incoming && owner == id {
                groups
                    .entry(target)
                    .or_default()
                    .push(self.modules[u.module].range(u.span));
            }
        }
        json!(groups
            .into_iter()
            .map(|(id, ranges)| if incoming {
                json!({"from":self.hierarchy_item(id),"fromRanges":ranges})
            } else {
                json!({"to":self.hierarchy_item(id),"fromRanges":ranges})
            })
            .collect::<Vec<_>>())
    }
    pub fn hover(&self, params: &Value) -> Value {
        let Some(u) = self.at(params) else {
            return Value::Null;
        };
        let Some(Target::Symbol(id)) = u.target.and_then(|t| self.canonical(t, 0)) else {
            return Value::Null;
        };
        let s = &self.symbols[id];
        let mut text = format!(
            "```sema\n{}\n```",
            s.signature.as_deref().unwrap_or(&s.name)
        );
        if let Some(doc) = &s.documentation {
            text.push_str("\n\n");
            text.push_str(doc);
        }
        if let Some(row) = &s.declared {
            text.push_str(&format!("\n\nDeclared effects: `!{{{}}}`", row.join(", ")));
        }
        if let Some(row) = &s.inferred {
            text.push_str(&format!("\n\nInferred effects: `!{{{}}}`", row.join(", ")));
        } else if matches!(s.kind, 6 | 12) {
            text.push_str("\n\nInferred effects: unknown (not proven pure).");
        }
        json!({"contents":{"kind":"markdown","value":text},"range":self.modules[u.module].range(u.span)})
    }
    pub fn workspace_symbols(&self, query: &str) -> Vec<Value> {
        let query = query.to_lowercase();
        self.symbols.iter().filter(|s|s.name.to_lowercase().contains(&query)).take(2048).map(|s|json!({
            "name":s.name,"kind":s.kind,"location":{"uri":self.modules[s.module].uri,"range":self.modules[s.module].range(s.selection)},
            "containerName":s.owner.map(|id|self.symbols[id].name.as_str()).unwrap_or(&self.modules[s.module].source.name)
        })).collect()
    }
    pub fn signature_help(&self, params: &Value) -> Value {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return Value::Null;
        };
        let Some(m) = self.modules.iter().position(|m| m.uri == uri) else {
            return Value::Null;
        };
        let at = offset(&self.modules[m].source.text, &params["position"]);
        let Some(u) = self
            .uses
            .iter()
            .filter(|u| u.module == m && u.call.is_some_and(|s| s.start <= at && at <= s.end))
            .min_by_key(|u| u.call.unwrap().end - u.call.unwrap().start)
        else {
            return Value::Null;
        };
        let Some(Target::Symbol(id)) = u.target.and_then(|t| self.canonical(t, 0)) else {
            return Value::Null;
        };
        let s = &self.symbols[id];
        let Some(label) = &s.signature else {
            return Value::Null;
        };
        let mut depth = 0i32;
        let mut active = 0usize;
        for token in self.modules[m].tokens_in(span(u.span.end, at)) {
            match token.tok {
                Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
                Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
                Tok::Comma if depth == 1 => active += 1,
                _ => {}
            }
        }
        let mut signature = json!({"label":label,"parameters":s.parameters.iter().map(|p|json!({"label":p})).collect::<Vec<_>>()});
        if let Some(doc) = &s.documentation {
            signature["documentation"] = json!(doc);
        }
        json!({"signatures":[signature],"activeSignature":0,"activeParameter":active.min(s.parameters.len().saturating_sub(1))})
    }
    pub fn completion(&self, params: &Value) -> Vec<Value> {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return Vec::new();
        };
        let Some(m) = self.modules.iter().position(|m| m.uri == uri) else {
            return Vec::new();
        };
        let at = offset(&self.modules[m].source.text, &params["position"]);
        if self.modules[m].source.module.is_none() && self.modules[m].source.kind != "native" {
            let mut text = self.modules[m].source.text.to_string();
            text.insert_str(at as usize, "__completion");
            if let Ok((ast, tokens)) = sema_core::parser::parse_with_tokens(&text) {
                let mut sources: Vec<_> = self
                    .modules
                    .iter()
                    .filter(|m| m.source.kind != "native")
                    .map(|m| m.source.clone())
                    .collect();
                if let Some(source) = sources
                    .iter_mut()
                    .find(|s| s.name == self.modules[m].source.name)
                {
                    source.text = text.into();
                    source.module = Some(std::sync::Arc::new(ast));
                    source.tokens = std::sync::Arc::new(tokens);
                    source.error = None;
                }
                let catalog = StaticCatalog {
                    root: self.root.clone(),
                    package: self.package.clone(),
                    aliases: self.aliases.clone(),
                    sources,
                    available: self.available.clone(),
                    lint_options: self.lint_options.clone(),
                };
                return Snapshot::build(catalog, self.generation).completion(params);
            }
        }
        let scope = self
            .scopes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.module == m && s.span.start <= at && at <= s.span.end)
            .min_by_key(|(_, s)| s.span.end - s.span.start)
            .map(|(id, _)| id)
            .unwrap_or(self.modules[m].scope);
        let mut candidates = BTreeMap::new();
        if let Some((head, mut segments)) =
            super::member_chain_before(&self.modules[m].source.text, at as usize)
        {
            segments.insert(0, head);
            if let Some(target) = self.resolve_path(scope, &segments, 0) {
                for (id, symbol) in self.symbols.iter().enumerate() {
                    if self.member(target, &symbol.name, 0) == Some(Target::Symbol(id)) {
                        candidates.insert(symbol.name.clone(), id);
                    }
                }
            }
        } else {
            let mut current = Some(scope);
            while let Some(scope) = current {
                for (name, ids) in &self.scopes[scope].bindings {
                    if let [id] = ids.as_slice() {
                        candidates.entry(name.clone()).or_insert(*id);
                    }
                }
                current = self.scopes[scope].parent;
            }
        }
        candidates.into_iter().take(2048).map(|(name,id)|{
            let resolved=self.canonical(Target::Symbol(id),0);
            let id=if let Some(Target::Symbol(id))=resolved{id}else{id};let s=&self.symbols[id];
            let mut item=json!({"label":name,"kind":if matches!(s.kind,6|12){3}else if matches!(s.kind,10|11|23){7}else{6}});
            if let Some(detail)=&s.signature {item["detail"]=json!(detail);}
            if let Some(doc)=&s.documentation {item["documentation"]=json!(doc);}
            item
        }).collect()
    }
    /// The renameable binding under the cursor, with the occurrence that names it.
    fn rename_binding(
        &self,
        params: &Value,
        new_name: Option<&str>,
    ) -> Result<(usize, &Use), String> {
        if !self.complete {
            return Err("Rename requires a complete parsed project".into());
        }
        if self
            .limitations
            .iter()
            .any(|s| s.contains("unmapped") || s.contains("Unmapped") || s.contains("unsupported"))
        {
            return Err("Rename is unsafe while source occurrences lack exact mappings".into());
        }
        let u = self
            .at(params)
            .ok_or("No static binding at this position")?;
        if u.path.len() != 1 {
            return Err("Member selections cannot rename their receiver binding".into());
        }
        let id = u.binding.ok_or("No unique lexical binding")?;
        let s = &self.symbols[id];
        if u.target.and_then(|target| self.canonical(target, 0))
            != self.canonical(Target::Symbol(id), 0)
        {
            return Err("Selected occurrence does not denote this lexical binding".into());
        }
        if !matches!(self.modules[s.module].source.kind, "project" | "test") || s.ambiguous {
            return Err("External or multiply-defined binding cannot be renamed safely".into());
        }
        if s.kind == 3 || matches!(s.kind, 6 | 8 | 22) {
            return Err(
                "Alias/member refactoring requires completeness not proven by this snapshot".into(),
            );
        }
        if self.scopes[s.scope]
            .bindings
            .get(&s.name)
            .is_none_or(|v| v.len() != 1)
        {
            return Err("Ambiguous declaration".into());
        }
        // Public names may be used by projects outside the indexed closure.
        if s.public {
            return Err("Public export consumers outside this project are not a proven complete reference set".into());
        }
        if s.parameter {
            if let Some(owner) = s.owner {
                if self.symbols[owner].public {
                    return Err(
                        "Public callable keyword consumers are outside the proven project closure"
                            .into(),
                    );
                }
                let call_sites: BTreeSet<_> = self
                    .uses
                    .iter()
                    .filter(|u| {
                        u.call.is_some()
                            && u.target.and_then(|t| self.canonical(t, 0))
                                == Some(Target::Symbol(owner))
                    })
                    .map(|u| (u.module, u.span.start, u.span.end))
                    .collect();
                if self.uses.iter().any(|u| {
                    !u.declaration
                        && u.target.and_then(|t| self.canonical(t, 0))
                            == Some(Target::Symbol(owner))
                        && !call_sites.contains(&(u.module, u.span.start, u.span.end))
                }) {
                    return Err(
                        "Callable escapes direct-call analysis; keyword consumers are not complete"
                            .into(),
                    );
                }
            }
        }
        if self.uses.iter().any(|u| {
            u.target.and_then(|t| self.canonical(t, 0)) == Some(Target::Symbol(id))
                && u.path.last() != Some(&s.name)
        }) {
            return Err("Renamed/re-exported consumer identity is not a lexical rename".into());
        }
        if let Some(name) = new_name {
            if sema_runtime::loader::ambient_namespace(name) {
                return Err(format!("'{name}' would capture an ambient namespace"));
            }
            let tokens = sema_core::lexer::lex(name).map_err(|_| "Invalid identifier")?;
            if !tokens.iter().any(|t| {
                matches!(&t.tok,Tok::Ident(n) if n==name)
                    && t.span.start == 0
                    && t.span.end == name.len() as u32
            }) || name.chars().any(char::is_whitespace)
            {
                return Err("New name must be one SEMA identifier".into());
            }
            if name != s.name && self.symbols.iter().any(|other| other.name == name) {
                return Err(format!(
                    "'{name}' would collide with an existing binding or capture a reference"
                ));
            }
        }
        Ok((id, u))
    }
    pub fn prepare_rename(&self, params: &Value) -> Result<Value, String> {
        let (id, u) = self.rename_binding(params, None)?;
        Ok(
            json!({"range":self.modules[u.module].range(u.span),"placeholder":self.symbols[id].name}),
        )
    }
    pub fn rename(
        &self,
        params: &Value,
        versions: &BTreeMap<String, i64>,
    ) -> Result<Value, String> {
        let name = params["newName"].as_str().ok_or("newName is required")?;
        let (id, _) = self.rename_binding(params, Some(name))?;
        let mut edits = BTreeMap::<String, Vec<Value>>::new();
        for u in &self.uses {
            if u.target.and_then(|t| self.canonical(t, 0)) == Some(Target::Symbol(id)) {
                edits
                    .entry(self.modules[u.module].uri.clone())
                    .or_default()
                    .push(json!({"range":self.modules[u.module].range(u.span),"newText":name}));
            }
        }
        Ok(
            json!({"documentChanges":edits.into_iter().map(|(uri,mut edits)|{
            edits.sort_by_cached_key(Value::to_string);edits.dedup();
            json!({"textDocument":{"uri":uri,"version":versions.get(&uri)},"edits":edits})
        }).collect::<Vec<_>>()}),
        )
    }
}

#[derive(Default)]
pub struct Workspace {
    roots: BTreeSet<PathBuf>,
    workspaces: BTreeSet<PathBuf>,
    snapshots: BTreeMap<PathBuf, Snapshot>,
    caches: BTreeMap<PathBuf, StaticSourceCache>,
    dirty: BTreeSet<PathBuf>,
    failures: BTreeMap<PathBuf, String>,
    pub versions: BTreeMap<String, i64>,
    lint_override: Option<LintOverride>,
    generation: u64,
}
impl Workspace {
    pub fn initialize(&mut self, params: &Value) {
        if let Some(folders) = params["workspaceFolders"].as_array() {
            for folder in folders {
                if let Some(path) = folder["uri"].as_str().and_then(uri_path) {
                    self.add_root(&path);
                }
            }
        } else if let Some(path) = params["rootUri"].as_str().and_then(uri_path) {
            self.add_root(&path);
        }
    }
    fn add_root(&mut self, path: &Path) {
        if !self.workspaces.insert(path.to_owned()) {
            return;
        }
        match discover_projects(path) {
            Ok(roots) => {
                let admitted: BTreeSet<_> = roots.into_iter().collect();
                self.roots
                    .retain(|root| !root.starts_with(path) || admitted.contains(root));
                self.snapshots
                    .retain(|root, _| !root.starts_with(path) || admitted.contains(root));
                self.caches
                    .retain(|root, _| !root.starts_with(path) || admitted.contains(root));
                self.dirty
                    .retain(|root| !root.starts_with(path) || admitted.contains(root));
                self.failures.remove(path);
                for root in admitted {
                    if self.roots.insert(root.clone()) {
                        self.dirty.insert(root);
                    }
                }
            }
            Err(error) => {
                self.snapshots.retain(|root, _| !root.starts_with(path));
                self.caches.retain(|root, _| !root.starts_with(path));
                self.roots.retain(|root| !root.starts_with(path));
                self.dirty.retain(|root| !root.starts_with(path));
                self.failures.insert(path.to_owned(), error);
            }
        }
    }
    pub fn invalidate(&mut self, uri: Option<&str>) {
        let Some(path) = uri.and_then(uri_path) else {
            return;
        };
        if path.file_name().is_some_and(|name| name == "sema.toml") {
            let folders: Vec<_> = self
                .workspaces
                .iter()
                .filter(|root| path.starts_with(root))
                .cloned()
                .collect();
            for folder in folders {
                self.workspaces.remove(&folder);
                self.add_root(&folder);
            }
        }
        let owners: Vec<_> = self
            .snapshots
            .iter()
            .filter(|(_, snapshot)| {
                snapshot
                    .modules
                    .iter()
                    .any(|m| m.source.path.as_ref() == Some(&path))
            })
            .map(|(root, _)| root.clone())
            .collect();
        if owners.is_empty() {
            if let Some(root) = nearest_project(&path) {
                self.roots.insert(root.clone());
                self.dirty.insert(root);
            }
        } else {
            self.dirty.extend(owners);
        }
        let failed: Vec<_> = self
            .failures
            .keys()
            .filter(|root| path.starts_with(root))
            .cloned()
            .collect();
        for folder in failed {
            self.workspaces.remove(&folder);
            self.add_root(&folder);
        }
    }
    pub fn folders(&mut self, params: &Value) {
        if let Some(removed) = params["event"]["removed"].as_array() {
            for folder in removed {
                if let Some(path) = folder["uri"].as_str().and_then(uri_path) {
                    self.roots.retain(|root| !root.starts_with(&path));
                    self.workspaces.retain(|root| !root.starts_with(&path));
                    self.snapshots.retain(|root, _| !root.starts_with(&path));
                    self.caches.retain(|root, _| !root.starts_with(&path));
                    self.dirty.retain(|root| !root.starts_with(&path));
                    self.failures.retain(|root, _| !root.starts_with(&path));
                }
            }
        }
        if let Some(added) = params["event"]["added"].as_array() {
            for folder in added {
                if let Some(path) = folder["uri"].as_str().and_then(uri_path) {
                    self.add_root(&path);
                }
            }
        }
    }
    pub fn ensure(
        &mut self,
        params: &Value,
        docs: &std::collections::HashMap<String, String>,
        full_workspace: bool,
    ) {
        let mut selected = BTreeSet::new();
        if let Some(uri) = params["textDocument"]["uri"]
            .as_str()
            .or_else(|| params["uri"].as_str())
        {
            selected.extend(
                self.snapshots
                    .iter()
                    .filter(|(_, snapshot)| snapshot.source(uri).is_some())
                    .map(|(root, _)| root.clone()),
            );
            if selected.is_empty() {
                if let Some(key) = virtual_project(uri) {
                    selected.extend(
                        self.roots
                            .iter()
                            .filter(|root| project_key(&file_uri(root)) == key)
                            .cloned(),
                    );
                }
            }
            if selected.is_empty() {
                if let Some(root) = uri_path(uri).and_then(|path| nearest_project(&path)) {
                    if self.roots.insert(root.clone()) {
                        self.dirty.insert(root.clone());
                    }
                    selected.insert(root);
                }
            }
        }
        if let Some(root) = params["item"]["data"]["project"]
            .as_str()
            .and_then(uri_path)
        {
            selected.insert(root);
        }
        let requested = params["rootUri"].as_str().and_then(uri_path);
        let refresh = params["refresh"].as_bool() == Some(true);
        if let Some(path) = &requested {
            if refresh {
                self.workspaces.remove(path);
            }
            if refresh || !self.roots.contains(path) {
                self.add_root(path);
            }
        }
        if refresh {
            if selected.is_empty() {
                self.dirty.extend(
                    self.roots
                        .iter()
                        .filter(|root| requested.as_ref().is_none_or(|path| root.starts_with(path)))
                        .cloned(),
                );
            } else {
                self.dirty.extend(selected.iter().cloned());
            }
        }
        if selected.is_empty() && !full_workspace {
            selected.extend(self.snapshots.keys().cloned());
            selected.extend(
                docs.keys()
                    .filter_map(|uri| uri_path(uri).and_then(|path| nearest_project(&path))),
            );
        }
        let pending: Vec<_> = self
            .dirty
            .iter()
            .filter(|root| {
                if selected.is_empty() {
                    full_workspace && requested.as_ref().is_none_or(|path| root.starts_with(path))
                } else {
                    selected.contains(*root)
                }
            })
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        let overlays = docs
            .iter()
            .filter_map(|(uri, text)| {
                let path = uri_path(uri)?;
                Some((std::fs::canonicalize(&path).unwrap_or(path), text.clone()))
            })
            .collect();
        for root in pending {
            self.dirty.remove(&root);
            self.generation += 1;
            match sema_runtime::loader::static_catalog(
                &root,
                &overlays,
                self.caches.entry(root.clone()).or_default(),
            ) {
                Ok(mut catalog) => {
                    if let Some(overrides) = &self.lint_override {
                        if let Err(error) = overrides.apply(&mut catalog.lint_options) {
                            self.snapshots.remove(&root);
                            self.failures.insert(root, error);
                            continue;
                        }
                    }
                    self.snapshots
                        .insert(root.clone(), Snapshot::build(catalog, self.generation));
                    self.failures.remove(&root);
                }
                Err(error) => {
                    self.snapshots.remove(&root);
                    self.failures.insert(root, error);
                }
            }
        }
    }
    pub fn snapshot(&self, params: &Value) -> Option<&Snapshot> {
        if let Some(uri) = params["textDocument"]["uri"].as_str() {
            return self.snapshots.values().find(|s| s.source(uri).is_some());
        }
        if let Some(project) = params["item"]["data"]["project"].as_str() {
            return self.snapshots.values().find(|s| s.project == project);
        }
        self.snapshots.values().next()
    }
    pub fn graph(&self, params: &Value) -> Value {
        if params["textDocument"]["uri"].is_string() {
            if let Some(snapshot) = self.snapshot(params) {
                return self.versioned_graph(snapshot.graph());
            }
        }
        let requested = params["rootUri"].as_str().and_then(uri_path);
        let mut graph = json!({"schema":"sema.project-graph/v1","projects":[],"modules":[],"symbols":[],"edges":[],"unresolved":[],"diagnostics":[],"resources":[],"lintDiagnostics":[],"lintRules":lint_rules()["rules"],"complete":true,"limitations":[],"generation":self.generation});
        for (root, snapshot) in &self.snapshots {
            if requested
                .as_ref()
                .is_some_and(|path| !root.starts_with(path))
            {
                continue;
            }
            let mut part = snapshot.graph();
            for key in [
                "projects",
                "modules",
                "symbols",
                "edges",
                "unresolved",
                "diagnostics",
                "resources",
                "limitations",
                "lintDiagnostics",
            ] {
                if let Value::Array(mut values) = part[key].take() {
                    graph[key].as_array_mut().unwrap().append(&mut values);
                }
            }
            if !snapshot.complete {
                graph["complete"] = json!(false);
            }
        }
        for (root, message) in &self.failures {
            if requested
                .as_ref()
                .is_some_and(|path| !root.starts_with(path))
            {
                continue;
            }
            graph["complete"] = json!(false);
            graph["diagnostics"]
                .as_array_mut()
                .unwrap()
                .push(catalog_diagnostic(root, message));
        }
        if graph["projects"].as_array().unwrap().is_empty() {
            graph["complete"] = json!(false);
            graph["limitations"].as_array_mut().unwrap().push(json!("No admitted project; open a source beneath sema.toml or supply a project/workspace root."));
        }
        for key in [
            "projects",
            "modules",
            "symbols",
            "edges",
            "unresolved",
            "diagnostics",
            "resources",
            "limitations",
            "lintDiagnostics",
        ] {
            let values = graph[key].as_array_mut().unwrap();
            values.sort_by_cached_key(Value::to_string);
            values.dedup();
        }
        self.versioned_graph(graph)
    }
    pub fn source(&self, uri: &str) -> Option<&str> {
        self.snapshots
            .values()
            .find_map(|s| s.source(uri))
            .or_else(|| embedded_uri_source(uri))
    }
    pub fn symbols(&self, query: &str) -> Value {
        json!(self
            .snapshots
            .values()
            .flat_map(|s| s.workspace_symbols(query))
            .take(2048)
            .collect::<Vec<_>>())
    }
    pub fn diagnostics(&self, include_lint: bool) -> Vec<Value> {
        let mut diagnostics: Vec<_> = self
            .snapshots
            .values()
            .flat_map(|s| s.diagnostics.iter().cloned())
            .collect();
        diagnostics.extend(
            self.failures
                .iter()
                .map(|(root, message)| catalog_diagnostic(root, message)),
        );
        for snapshot in self.snapshots.values() {
            for (module, finding) in &snapshot.lint_records {
                if include_lint || snapshot.lint_options.enforces(finding) {
                    let mut diagnostic = snapshot.lint_json(*module, finding);
                    self.version_diagnostic(&mut diagnostic);
                    diagnostics.push(diagnostic);
                }
            }
        }
        diagnostics
    }
}

pub fn index_project(root: &Path) -> Result<Value, String> {
    let metadata = std::fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("index root must be a real directory, not a symlink".into());
    }
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut workspace = Workspace::default();
    workspace.add_root(&root);
    workspace.ensure(&Value::Null, &Default::default(), true);
    Ok(workspace.graph(&Value::Null))
}

impl Snapshot {
    pub fn document_symbols(&self, params: &Value) -> Value {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return json!([]);
        };
        let Some(module) = self.modules.iter().position(|m| m.uri == uri) else {
            return json!([]);
        };
        let mut children = BTreeMap::<Option<usize>, Vec<usize>>::new();
        for (id, symbol) in self
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.module == module)
        {
            children.entry(symbol.owner).or_default().push(id);
        }
        fn node(
            snapshot: &Snapshot,
            id: usize,
            children: &BTreeMap<Option<usize>, Vec<usize>>,
        ) -> Value {
            let symbol = &snapshot.symbols[id];
            let module = &snapshot.modules[symbol.module];
            let mut value = json!({"name":symbol.name,"kind":symbol.kind,"range":module.range(symbol.span),"selectionRange":module.range(symbol.selection)});
            if let Some(ids) = children.get(&Some(id)) {
                value["children"] = json!(ids
                    .iter()
                    .map(|id| node(snapshot, *id, children))
                    .collect::<Vec<_>>());
            }
            value
        }
        json!(children
            .get(&None)
            .into_iter()
            .flatten()
            .map(|id| node(self, *id, &children))
            .collect::<Vec<_>>())
    }
}

fn native_rows() -> impl Iterator<Item = &'static sema_runtime::native_registry::NativeSignature> {
    use sema_runtime::native_registry::{self, NativeModule};
    native_registry::all().filter(|signature| {
        signature.name != "*"
            && !matches!(signature.module, NativeModule::Receiver(_))
            && (signature.module != NativeModule::Builtin
                || native_registry::is_statically_routed_builtin(signature.name))
    })
}

fn render_native_source(
    rows: impl Iterator<Item = &'static sema_runtime::native_registry::NativeSignature>,
    mut record: impl FnMut(&sema_runtime::native_registry::NativeSignature, Span, Span),
) -> String {
    let mut text = String::new();
    for signature in rows {
        let start = text.len() as u32;
        text.push_str(&signature.signature());
        let end = text.len() as u32;
        text.push('\n');
        let name = start + signature.module.prefix().len() as u32;
        record(
            signature,
            span(start, end),
            span(name, name + signature.name.len() as u32),
        );
    }
    text
}

/// Read catalog-owned source, including unused/invalid installed code, without
/// constructing a semantic snapshot or parsing/evaluating the requested file.
pub fn source_project(root: &Path, uri: &str) -> Result<Value, String> {
    let roots = discover_projects(root)?;
    if let Some(path) = uri_path(uri) {
        let project = roots
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
            .ok_or("source URI is not in the bounded workspace catalog")?;
        let text = sema_runtime::loader::static_source_text(project, &path)?;
        return Ok(json!({"uri":uri,"text":text,"languageId":"sema"}));
    }
    let parsed = url::Url::parse(uri).map_err(|e| e.to_string())?;
    if parsed.scheme() != "sema" {
        return Err("only catalogued file: and sema: sources are supported".into());
    }
    let context =
        virtual_project(uri).ok_or("virtual source URI requires its catalog project context")?;
    if !roots
        .iter()
        .any(|root| project_key(&file_uri(root)) == context)
    {
        return Err("virtual source belongs to another workspace".into());
    }
    let text = if let Some(text) = embedded_uri_source(uri) {
        text.to_owned()
    } else if let Some(name) = parsed
        .path()
        .strip_prefix("native/")
        .and_then(|path| path.strip_suffix(".sema"))
    {
        if name == "types" {
            sema_runtime::check::builtin_type_names().join("\n") + "\n"
        } else {
            let text = render_native_source(
                native_rows().filter(|signature| signature.module.label() == name),
                |_, _, _| {},
            );
            if text.is_empty()
                && !sema_runtime::loader::native_module_names().any(|known| known == name)
            {
                return Err("unknown reflected native module".into());
            }
            text
        }
    } else {
        return Err("unknown embedded source URI".into());
    };
    Ok(json!({"uri":uri,"text":text,"languageId":"sema"}))
}

fn catalog_diagnostic(root: &Path, message: &str) -> Value {
    let lint = message.starts_with("LINT001:");
    json!({"uri":file_uri(&if lint {root.join("sema.toml")}else{root.to_owned()}),"range":range("",span(0,0)),"severity":1,
        "code":if lint {"LINT001"}else{"index-incomplete"},"message":message})
}
