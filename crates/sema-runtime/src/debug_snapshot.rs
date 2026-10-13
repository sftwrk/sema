//! Immutable, bounded source and declaration snapshots for one run.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use sema_core::ast::{
    AssignTarget, Block, CallArgs, Decl, DeclKind, Expr, ExprKind, FStringPart, FnDef, Module,
    Stmt, StmtKind, Type, TypeKind, WithHead,
};
use sema_core::math_ast::{EqItem, EqItemKind, MathExpr, MathKind};
use sema_core::span::Span;
use sha2::{Digest, Sha256};

use crate::journal::{create_new_private_directory, secure_directory, secure_file};
use crate::json;

pub(crate) const SOURCE_SNAPSHOT_SCHEMA: &str = "sema.source-snapshot/v4";
pub(crate) const EXECUTION_PROVENANCE_SCHEMA: &str = "sema.execution-provenance/v4";
pub(crate) const SOURCE_SET_DIGEST_DOMAIN: &str = "sema.source-set/v1";
pub(crate) const PATCH_LINEAGE_DIGEST_DOMAIN: &str = "sema.patch-lineage-ids/v1";
pub(crate) const DECLARATION_NODE_ID_DOMAIN: &str = "sema.declaration-node/v1";
pub(crate) const DECLARATION_AST_DIGEST_DOMAIN: &str = "sema.declaration-ast/v1";
pub(crate) const AST_NODE_ID_DOMAIN: &str = "sema.ast-node/v1";
pub(crate) const AST_NODE_DIGEST_DOMAIN: &str = "sema.ast-node-index/v1";
pub(crate) const PARSER_BUILD_DIGEST_DOMAIN: &str = "sema.parser-ast-index-build-source/v1";
pub(crate) const SOURCE_INDEX_PATH: &str = "sources/index.json";
pub(crate) const SOURCE_ID_PREFIX: &str = "source-";
pub(crate) const DECLARATION_NODE_ID_PREFIX: &str = "node-";
pub(crate) const AST_NODE_ID_PREFIX: &str = "ast-";
pub(crate) const MAX_SNAPSHOT_SOURCES: usize = 1_024;
pub(crate) const MAX_SNAPSHOT_SOURCE_BYTES: u64 = 1_048_576;
pub(crate) const MAX_SNAPSHOT_TOTAL_BYTES: u64 = 8_388_608;
pub(crate) const MAX_DECLARATIONS_PER_SOURCE: usize = 4_096;
/// Keeps the complete index below the shared 100,000-member JSON decoder cap,
/// even with the maximum 1,024 source entries.
pub(crate) const MAX_SNAPSHOT_DECLARATIONS: usize = 15_000;
pub(crate) const MAX_AST_NODES_PER_SOURCE: usize = 16_384;
pub(crate) const MAX_SNAPSHOT_AST_NODES: usize = 12_500;
pub(crate) const MAX_SNAPSHOT_INDEX_NODES: usize = 12_500;
pub(crate) const MAX_SOURCE_INDEX_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_MODULE_ID_CHARS: usize = 512;
pub(crate) const MAX_DECLARATION_NAME_CHARS: usize = 512;
pub(crate) const MAX_PATCH_LINEAGE_IDS: usize = 1_024;
pub(crate) const MAX_PATCH_LINEAGE_ID_CHARS: usize = 128;
pub(crate) const MAX_PROVENANCE_STDLIB_LABEL_BYTES: usize = 16 * 1024;
pub(crate) const MAX_PROVENANCE_PATCH_ID_BYTES: usize = 32 * 1024;
pub(crate) const MAX_EXECUTION_PROVENANCE_BYTES: usize = 48 * 1024;
pub(crate) const PARSER_VERSION_REASON: &str =
    "source digest identifies the parser and AST-index producer implementation";
pub(crate) const DECLARATION_AST_REASON: &str = "this digest intentionally covers parsed top-level declarations; nested statements, expressions, and equation nodes use the separate AST-node index";
pub(crate) const AST_NODE_REASON: &str = "identities cover parsed statements, ordinary expressions, equation items, and symbolic math expressions at publication";
pub(crate) const BASE_AST_REASON: &str =
    "sema-core exposes no deterministic canonical AST serialization";
pub(crate) const EFFECTIVE_AST_STABLE_REASON: &str =
    "pinned sources are effective at publication, but no canonical AST serialization exists";
pub(crate) const EFFECTIVE_AST_MUTABLE_REASON: &str = "pinned sources are effective at publication, but no canonical AST serialization exists and later live patches are journaled";
pub(crate) const EFFECTIVE_AST_OVERLAY_REASON: &str = "verified persistent patches alter callable bindings and no canonical post-overlay AST serialization exists";
pub(crate) const PATCH_STAGED_REASON: &str = "staged healing cannot mutate this process";
pub(crate) const PATCH_LIVE_REASON: &str =
    "live patches may occur later and are authoritative in the journal";
pub(crate) const PATCH_PERSISTENT_REASON: &str =
    "active persistent patch ids were revalidated after replay";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PatchMode {
    Staged,
    Live,
    Persistent,
}

impl PatchMode {
    fn mutable_after_publication(self) -> bool {
        !matches!(self, PatchMode::Staged)
    }
}

/// Where one captured source entry came from in the effective program:
/// a project/package file, the canonical embedded standard library, or a
/// verified persistent patch overlay (`patch:<id>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceOrigin<'a> {
    File,
    Stdlib,
    Patch(&'a str),
}

impl SourceOrigin<'_> {
    fn label(&self) -> String {
        match self {
            SourceOrigin::File => "file".to_string(),
            SourceOrigin::Stdlib => "stdlib".to_string(),
            SourceOrigin::Patch(id) => format!("patch:{id}"),
        }
    }
}

/// One effective module to pin: borrowed views only, so the capture-off path
/// never clones sources or ASTs and the capture-on path adds no copies.
pub(crate) struct SnapshotModule<'a> {
    pub(crate) module_id: &'a str,
    pub(crate) source: &'a str,
    pub(crate) module: &'a Module,
    pub(crate) origin: SourceOrigin<'a>,
}

pub(crate) struct SourceSnapshotRequest<'a> {
    pub(crate) modules: &'a [SnapshotModule<'a>],
    pub(crate) embedded_stdlib: &'a [String],
    pub(crate) shadowed_stdlib: &'a [String],
    pub(crate) active_patch_ids: &'a [String],
    pub(crate) patch_mode: PatchMode,
}

#[derive(Debug)]
pub(crate) struct SourceSnapshotPin {
    pub(crate) digest: String,
    pub(crate) bytes: u64,
    pub(crate) execution_provenance: String,
    pub(crate) node_links: SourceNodeLinks,
}

#[derive(Debug)]
pub(crate) struct SourceNodeLink {
    pub(crate) source_id: String,
    pub(crate) node_id: String,
}

#[derive(Debug, Default)]
pub(crate) struct SourceNodeLinks {
    expressions: BTreeMap<String, BTreeMap<(u32, u32), Option<SourceNodeLink>>>,
}

impl SourceNodeLinks {
    pub(crate) fn get(&self, module_id: &str, span: Span) -> Option<&SourceNodeLink> {
        self.expressions
            .get(module_id)?
            .get(&(span.start, span.end))?
            .as_ref()
    }
}

struct DeclarationSummary {
    node_id: String,
    kind: String,
    name: String,
    start: u32,
    end: u32,
}

#[derive(Clone)]
struct AstNodeSummary {
    node_id: String,
    parent_id: String,
    kind: &'static str,
    start: u32,
    end: u32,
}

struct SourceSummary<'a> {
    source_id: String,
    module_id: &'a str,
    source: &'a str,
    digest: String,
    origin: String,
    declarations: Vec<DeclarationSummary>,
    ast_nodes: Vec<AstNodeSummary>,
}

/// Persist the exact already-parsed source strings and their bounded top-level
/// declaration summaries. No live project path is recorded or consulted.
pub(crate) fn write_source_snapshot_with_provenance(
    run_dir: &Path,
    run_id: &str,
    request: &SourceSnapshotRequest<'_>,
) -> Result<SourceSnapshotPin, String> {
    let modules = request.modules;
    validate_label(run_id, 512, "run id")?;
    if modules.len() > MAX_SNAPSHOT_SOURCES {
        return Err(format!(
            "source snapshot exceeds the {MAX_SNAPSHOT_SOURCES}-module limit"
        ));
    }
    let mut total_bytes = 0_u64;
    let mut declaration_count = 0_usize;
    let mut ast_node_count = 0_usize;
    let mut module_ids = BTreeSet::new();
    let mut source_ids = BTreeSet::new();
    let mut summaries = Vec::with_capacity(modules.len());
    for entry in modules {
        let module_id = entry.module_id;
        let source = entry.source;
        let module = entry.module;
        validate_label(module_id, MAX_MODULE_ID_CHARS, "module id")?;
        if !module_ids.insert(module_id) {
            return Err(format!(
                "source snapshot contains duplicate module id {module_id:?}"
            ));
        }
        let bytes = source.len() as u64;
        if bytes > MAX_SNAPSHOT_SOURCE_BYTES {
            return Err(format!(
                "source snapshot module {module_id:?} exceeds the {MAX_SNAPSHOT_SOURCE_BYTES}-byte file limit"
            ));
        }
        total_bytes = total_bytes
            .checked_add(bytes)
            .ok_or_else(|| "source snapshot byte count overflowed".to_string())?;
        if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES {
            return Err(format!(
                "source snapshot exceeds the {MAX_SNAPSHOT_TOTAL_BYTES}-byte aggregate limit"
            ));
        }
        if module.decls.len() > MAX_DECLARATIONS_PER_SOURCE {
            return Err(format!(
                "source snapshot module {module_id:?} exceeds the {MAX_DECLARATIONS_PER_SOURCE}-declaration limit"
            ));
        }
        declaration_count = declaration_count
            .checked_add(module.decls.len())
            .ok_or_else(|| "source snapshot declaration count overflowed".to_string())?;
        if declaration_count > MAX_SNAPSHOT_DECLARATIONS {
            return Err(format!(
                "source snapshot exceeds the {MAX_SNAPSHOT_DECLARATIONS}-declaration aggregate limit"
            ));
        }
        let digest = sha256_hex(source.as_bytes());
        let source_id = stable_source_id(module_id, source);
        let declarations = module
            .decls
            .iter()
            .map(|declaration| summarize_declaration(declaration, source, &source_id))
            .collect::<Result<Vec<_>, _>>()?;
        let ast_nodes = summarize_ast_nodes(module, source, &source_id, &declarations)?;
        if ast_nodes.len() > MAX_AST_NODES_PER_SOURCE {
            return Err(format!(
                "source snapshot module {module_id:?} exceeds the {MAX_AST_NODES_PER_SOURCE}-AST-node limit"
            ));
        }
        ast_node_count = ast_node_count
            .checked_add(ast_nodes.len())
            .ok_or_else(|| "source snapshot AST node count overflowed".to_string())?;
        if ast_node_count > MAX_SNAPSHOT_AST_NODES {
            return Err(format!(
                "source snapshot exceeds the {MAX_SNAPSHOT_AST_NODES}-AST-node aggregate limit"
            ));
        }
        if declaration_count + ast_node_count > MAX_SNAPSHOT_INDEX_NODES {
            return Err(format!(
                "source snapshot exceeds the {MAX_SNAPSHOT_INDEX_NODES}-node JSON index limit"
            ));
        }
        if !source_ids.insert(source_id.clone()) {
            return Err("source snapshot contains a duplicate content identity".into());
        }
        summaries.push(SourceSummary {
            source_id,
            module_id,
            source,
            digest,
            origin: entry.origin.label(),
            declarations,
            ast_nodes,
        });
    }

    validate_origins(modules, request)?;
    validate_stdlib_sets(&summaries, request.embedded_stdlib, request.shadowed_stdlib)?;
    validate_patch_ids(request.active_patch_ids, request.patch_mode)?;
    let index_bytes = preflight_index_bytes(
        run_id,
        &summaries,
        total_bytes,
        declaration_count,
        ast_node_count,
    )?;
    if index_bytes > MAX_SOURCE_INDEX_BYTES as usize {
        return Err(format!(
            "source snapshot index exceeds the {MAX_SOURCE_INDEX_BYTES}-byte limit"
        ));
    }
    let execution_provenance = encode_execution_provenance(request, &summaries)?;
    let node_links = source_node_links(&summaries, request.patch_mode);

    let sources_dir = run_dir.join("sources");
    create_new_private_directory(&sources_dir).map_err(|error| {
        format!(
            "cannot create source snapshot directory {}: {error}",
            sources_dir.display()
        )
    })?;
    let result = (|| {
        secure_directory(&sources_dir)?;
        for summary in &summaries {
            let path = sources_dir.join(format!("{}.sema", summary.source_id));
            write_new_file(&path, summary.source.as_bytes(), "source snapshot")?;
        }

        let index = encode_index(
            run_id,
            &summaries,
            total_bytes,
            declaration_count,
            ast_node_count,
            index_bytes,
        )?;
        let index_path = sources_dir.join("index.json");
        write_new_file(&index_path, &index, "source snapshot index")?;
        sync_snapshot_directory(&sources_dir)?;
        Ok(SourceSnapshotPin {
            digest: sha256_hex(&index),
            bytes: index.len() as u64,
            execution_provenance,
            node_links,
        })
    })();
    match result {
        Ok(pin) => Ok(pin),
        Err(error) => match fs::remove_dir_all(&sources_dir) {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; cannot remove partial source snapshot {}: {cleanup}",
                sources_dir.display()
            )),
        },
    }
}

fn source_node_links(summaries: &[SourceSummary<'_>], patch_mode: PatchMode) -> SourceNodeLinks {
    if patch_mode != PatchMode::Staged {
        return SourceNodeLinks::default();
    }
    let mut expressions = BTreeMap::new();
    for source in summaries {
        let module = expressions
            .entry(source.module_id.to_string())
            .or_insert_with(BTreeMap::new);
        for node in source
            .ast_nodes
            .iter()
            .filter(|node| node.kind == "expression")
        {
            let key = (node.start, node.end);
            let link = SourceNodeLink {
                source_id: source.source_id.clone(),
                node_id: node.node_id.clone(),
            };
            if module.insert(key, Some(link)).is_some() {
                module.insert(key, None);
            }
        }
    }
    SourceNodeLinks { expressions }
}

#[cfg(test)]
pub(crate) fn write_source_snapshot(
    run_dir: &Path,
    run_id: &str,
    modules: &[(String, String, Module)],
) -> Result<SourceSnapshotPin, String> {
    let mut complete = modules.to_vec();
    let mut embedded = Vec::new();
    let mut shadowed = Vec::new();
    for (module_id, source) in crate::stdlib::STDLIB {
        if complete
            .iter()
            .any(|(existing_id, _, _)| existing_id == module_id)
        {
            // Caller-supplied source remains a file even when its bytes equal
            // the embedded source. Only this helper's own injection is stdlib.
            shadowed.push((*module_id).to_string());
        } else {
            embedded.push((*module_id).to_string());
            complete.push((
                (*module_id).to_string(),
                (*source).to_string(),
                sema_core::parser::parse(source)
                    .map_err(|error| format!("test stdlib parse failed: {}", error.message))?,
            ));
        }
    }
    let entries = complete
        .iter()
        .map(|(module_id, source, module)| SnapshotModule {
            module_id,
            source,
            module,
            origin: if embedded.iter().any(|name| name == module_id) {
                SourceOrigin::Stdlib
            } else {
                SourceOrigin::File
            },
        })
        .collect::<Vec<_>>();
    write_source_snapshot_with_provenance(
        run_dir,
        run_id,
        &SourceSnapshotRequest {
            modules: &entries,
            embedded_stdlib: &embedded,
            shadowed_stdlib: &shadowed,
            active_patch_ids: &[],
            patch_mode: PatchMode::Staged,
        },
    )
}

fn encode_index(
    run_id: &str,
    sources: &[SourceSummary<'_>],
    total_bytes: u64,
    declaration_count: usize,
    ast_node_count: usize,
    capacity: usize,
) -> Result<Vec<u8>, String> {
    let mut encoded = String::with_capacity(capacity);
    write_index(
        &mut encoded,
        run_id,
        sources,
        total_bytes,
        declaration_count,
        ast_node_count,
    )
    .map_err(|_| "cannot encode preflighted source snapshot index".to_string())?;
    if encoded.len() != capacity {
        return Err("source snapshot index preflight length changed during encoding".into());
    }
    Ok(encoded.into_bytes())
}

struct IndexCounter {
    bytes: usize,
}

impl fmt::Write for IndexCounter {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.bytes = self.bytes.checked_add(value.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

fn preflight_index_bytes(
    run_id: &str,
    sources: &[SourceSummary<'_>],
    total_bytes: u64,
    declaration_count: usize,
    ast_node_count: usize,
) -> Result<usize, String> {
    let mut counter = IndexCounter { bytes: 0 };
    write_index(
        &mut counter,
        run_id,
        sources,
        total_bytes,
        declaration_count,
        ast_node_count,
    )
    .map_err(|_| "source snapshot index size overflowed during preflight".to_string())?;
    Ok(counter.bytes)
}

fn write_index(
    output: &mut impl fmt::Write,
    run_id: &str,
    sources: &[SourceSummary<'_>],
    total_bytes: u64,
    declaration_count: usize,
    ast_node_count: usize,
) -> fmt::Result {
    let declaration_ast_digest = declaration_ast_digest(sources);
    let ast_node_digest = ast_node_digest(sources);
    write!(
        output,
        "{{\"schema\":\"{SOURCE_SNAPSHOT_SCHEMA}\",\"run_id\":\"{}\",\"source_count\":{},\"total_bytes\":{total_bytes},\"declaration_count\":{declaration_count},\"declaration_ast_sha256\":\"{declaration_ast_digest}\",\"ast_node_count\":{ast_node_count},\"ast_node_sha256\":\"{ast_node_digest}\",\"sources\":[",
        json::escape(run_id),
        sources.len(),
    )?;
    for (source_index, source) in sources.iter().enumerate() {
        if source_index > 0 {
            output.write_char(',')?;
        }
        write!(
            output,
            "{{\"source_id\":\"{}\",\"module_id\":\"{}\",\"origin\":\"{}\",\"content_path\":\"sources/{}.sema\",\"sha256\":\"{}\",\"bytes\":{},\"declarations\":[",
            source.source_id,
            json::escape(source.module_id),
            json::escape(&source.origin),
            source.source_id,
            source.digest,
            source.source.len(),
        )?;
        for (declaration_index, declaration) in source.declarations.iter().enumerate() {
            if declaration_index > 0 {
                output.write_char(',')?;
            }
            write!(
                output,
                "{{\"node_id\":\"{}\",\"kind\":\"{}\",\"name\":\"{}\",\"span\":{{\"start\":{},\"end\":{}}}}}",
                declaration.node_id,
                json::escape(&declaration.kind),
                json::escape(&declaration.name),
                declaration.start,
                declaration.end,
            )?;
        }
        output.write_str("],\"ast_nodes\":[")?;
        for (node_index, node) in source.ast_nodes.iter().enumerate() {
            if node_index > 0 {
                output.write_char(',')?;
            }
            write!(
                output,
                "{{\"node_id\":\"{}\",\"parent_id\":\"{}\",\"kind\":\"{}\",\"span\":{{\"start\":{},\"end\":{}}}}}",
                node.node_id,
                node.parent_id,
                node.kind,
                node.start,
                node.end,
            )?;
        }
        output.write_str("]}")?;
    }
    output.write_str("]}\n")
}

/// Origins must exactly describe the request lineage: every embedded-stdlib
/// module carries `stdlib`, every verified active patch id appears as exactly
/// one `patch:<id>` entry, and everything else (including explicit shadows)
/// is a project/package `file`. A mismatch is a hard capture failure.
fn validate_origins(
    modules: &[SnapshotModule<'_>],
    request: &SourceSnapshotRequest<'_>,
) -> Result<(), String> {
    let embedded = request
        .embedded_stdlib
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let mut patch_entries = BTreeSet::new();
    for entry in modules {
        match entry.origin {
            SourceOrigin::Stdlib => {
                if !embedded.contains(entry.module_id) {
                    return Err(format!(
                        "source snapshot marks {:?} as stdlib without an embedded classification",
                        entry.module_id
                    ));
                }
            }
            SourceOrigin::File => {
                if embedded.contains(entry.module_id) {
                    return Err(format!(
                        "source snapshot marks embedded stdlib module {:?} as a project file",
                        entry.module_id
                    ));
                }
            }
            SourceOrigin::Patch(id) => {
                validate_label(id, MAX_PATCH_LINEAGE_ID_CHARS, "patch origin id")?;
                if !request.active_patch_ids.iter().any(|active| active == id) {
                    return Err(format!(
                        "source snapshot records patch origin {id:?} that is not an active patch"
                    ));
                }
                if !patch_entries.insert(id) {
                    return Err(format!(
                        "source snapshot records duplicate patch origin {id:?}"
                    ));
                }
            }
        }
    }
    for id in request.active_patch_ids {
        if !patch_entries.contains(id.as_str()) {
            return Err(format!(
                "source snapshot is missing the effective source for active patch {id:?}"
            ));
        }
    }
    Ok(())
}

fn validate_stdlib_sets(
    sources: &[SourceSummary<'_>],
    embedded: &[String],
    shadowed: &[String],
) -> Result<(), String> {
    let canonical = crate::stdlib::STDLIB
        .iter()
        .map(|(module, source)| (*module, *source))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut classified = BTreeSet::new();
    let mut aggregate_bytes = 0_usize;
    for (label, modules) in [("embedded", embedded), ("shadowed", shadowed)] {
        for module in modules {
            validate_label(module, MAX_MODULE_ID_CHARS, "standard-library module id")?;
            let Some(source) = sources.iter().find(|source| source.module_id == module) else {
                return Err(format!(
                    "source snapshot {label} standard-library module {module:?} is absent"
                ));
            };
            let Some(canonical_source) = canonical.get(module.as_str()) else {
                return Err(format!(
                    "source snapshot classifies unknown standard-library module {module:?}"
                ));
            };
            // Embedded origin requires canonical bytes, but canonical bytes do
            // not establish embedded origin: a file may be an exact source copy.
            // validate_origins separately requires the origin/catalog agreement.
            if label == "embedded" && source.source != *canonical_source {
                return Err(format!(
                    "source snapshot standard-library module {module:?} has the wrong embedded/shadowed classification"
                ));
            }
            if !classified.insert(module.as_str()) {
                return Err(format!(
                    "source snapshot standard-library module {module:?} is classified twice"
                ));
            }
            aggregate_bytes = aggregate_bytes
                .checked_add(module.len())
                .ok_or_else(|| "standard-library provenance byte count overflowed".to_string())?;
            if aggregate_bytes > MAX_PROVENANCE_STDLIB_LABEL_BYTES {
                return Err(format!(
                    "standard-library provenance labels exceed the {MAX_PROVENANCE_STDLIB_LABEL_BYTES}-byte aggregate limit"
                ));
            }
        }
    }
    if classified.len() != canonical.len()
        || canonical.keys().any(|module| !classified.contains(module))
    {
        return Err("source snapshot standard-library classification is incomplete".into());
    }
    Ok(())
}

fn validate_patch_ids(ids: &[String], mode: PatchMode) -> Result<(), String> {
    if ids.len() > MAX_PATCH_LINEAGE_IDS {
        return Err(format!(
            "source snapshot exceeds the {MAX_PATCH_LINEAGE_IDS}-patch lineage limit"
        ));
    }
    if !matches!(mode, PatchMode::Persistent) && !ids.is_empty() {
        return Err("non-persistent source snapshot cannot contain active patch ids".into());
    }
    let mut unique = BTreeSet::new();
    let mut aggregate_bytes = 0_usize;
    for id in ids {
        validate_label(id, MAX_PATCH_LINEAGE_ID_CHARS, "patch id")?;
        if !unique.insert(id) {
            return Err(format!(
                "source snapshot contains duplicate active patch id {id:?}"
            ));
        }
        aggregate_bytes = aggregate_bytes
            .checked_add(id.len())
            .ok_or_else(|| "patch lineage byte count overflowed".to_string())?;
        if aggregate_bytes > MAX_PROVENANCE_PATCH_ID_BYTES {
            return Err(format!(
                "patch lineage ids exceed the {MAX_PROVENANCE_PATCH_ID_BYTES}-byte aggregate limit"
            ));
        }
    }
    Ok(())
}

fn encode_execution_provenance(
    request: &SourceSnapshotRequest<'_>,
    sources: &[SourceSummary<'_>],
) -> Result<String, String> {
    let runtime_version = env!("CARGO_PKG_VERSION");
    let source_set_digest = source_set_digest(
        &sources
            .iter()
            .map(|source| (source.module_id.to_string(), source.source_id.clone()))
            .collect::<Vec<_>>(),
    );
    let patch_digest = patch_lineage_digest(request.patch_mode, request.active_patch_ids);
    let declaration_ast_digest = declaration_ast_digest(sources);
    let ast_node_digest = ast_node_digest(sources);
    let declaration_count = sources
        .iter()
        .map(|source| source.declarations.len())
        .sum::<usize>();
    let ast_node_count = sources
        .iter()
        .map(|source| source.ast_nodes.len())
        .sum::<usize>();
    let mutable = request.patch_mode.mutable_after_publication();
    let (effective_availability, effective_reason) = if request.active_patch_ids.is_empty() {
        (
            "unavailable_no_canonical_serialization",
            if mutable {
                EFFECTIVE_AST_MUTABLE_REASON
            } else {
                EFFECTIVE_AST_STABLE_REASON
            },
        )
    } else {
        (
            "unavailable_after_patch_overlay",
            EFFECTIVE_AST_OVERLAY_REASON,
        )
    };
    let (patch_availability, patch_reason) = match request.patch_mode {
        PatchMode::Staged => ("not_applicable", PATCH_STAGED_REASON),
        PatchMode::Live => ("none_at_publication", PATCH_LIVE_REASON),
        PatchMode::Persistent => ("verified_at_publication", PATCH_PERSISTENT_REASON),
    };
    let parser_build_digest = parser_build_digest();
    let encoded = format!(
        "{{\"schema\":\"{EXECUTION_PROVENANCE_SCHEMA}\",\"capture_phase\":\"after_persistent_patch_replay_before_module_top_level\",\"source_fidelity\":\"immutable_original\",\"runtime_implementation\":\"sema-runtime\",\"runtime_version\":\"{}\",\"parser\":{{\"implementation\":\"sema-core\",\"version_availability\":\"workspace_package_and_source_digest\",\"version\":\"{}\",\"build_source_domain\":\"{PARSER_BUILD_DIGEST_DOMAIN}\",\"build_source_sha256\":\"{parser_build_digest}\",\"reason\":\"{PARSER_VERSION_REASON}\"}},\"stdlib\":{{\"status\":\"canonical_embedded_content_or_explicit_shadow\",\"embedded_module_ids\":{},\"shadowed_module_ids\":{}}},\"source_set\":{{\"availability\":\"pinned\",\"algorithm\":\"sha256\",\"domain\":\"{SOURCE_SET_DIGEST_DOMAIN}\",\"sha256\":\"{source_set_digest}\"}},\"declaration_ast\":{{\"availability\":\"pinned_top_level\",\"algorithm\":\"sha256\",\"domain\":\"{DECLARATION_AST_DIGEST_DOMAIN}\",\"sha256\":\"{declaration_ast_digest}\",\"node_id_domain\":\"{DECLARATION_NODE_ID_DOMAIN}\",\"node_count\":{declaration_count},\"scope\":\"top_level_declarations\",\"mutable_after_publication\":{mutable},\"reason\":\"{DECLARATION_AST_REASON}\"}},\"ast_nodes\":{{\"availability\":\"pinned_nested\",\"algorithm\":\"sha256\",\"domain\":\"{AST_NODE_DIGEST_DOMAIN}\",\"sha256\":\"{ast_node_digest}\",\"node_id_domain\":\"{AST_NODE_ID_DOMAIN}\",\"node_count\":{ast_node_count},\"scope\":\"statements_expressions_equations\",\"mutable_after_publication\":{mutable},\"reason\":\"{AST_NODE_REASON}\"}},\"base_ast\":{{\"availability\":\"unavailable_no_canonical_serialization\",\"algorithm\":\"none\",\"domain\":\"none\",\"sha256\":null,\"reason\":\"{BASE_AST_REASON}\"}},\"effective_ast\":{{\"availability\":\"{effective_availability}\",\"algorithm\":\"none\",\"domain\":\"none\",\"sha256\":null,\"reason\":\"{}\"}},\"patch_lineage\":{{\"availability\":\"{patch_availability}\",\"algorithm\":\"sha256\",\"domain\":\"{PATCH_LINEAGE_DIGEST_DOMAIN}\",\"sha256\":\"{patch_digest}\",\"count\":{},\"patch_ids\":{},\"mutable_after_publication\":{mutable},\"reason\":\"{}\"}}}}",
        json::escape(runtime_version),
        json::escape(sema_core::VERSION),
        encode_string_array(request.embedded_stdlib),
        encode_string_array(request.shadowed_stdlib),
        json::escape(effective_reason),
        request.active_patch_ids.len(),
        encode_string_array(request.active_patch_ids),
        json::escape(patch_reason),
    );
    if encoded.len() > MAX_EXECUTION_PROVENANCE_BYTES {
        return Err(format!(
            "execution provenance exceeds the {MAX_EXECUTION_PROVENANCE_BYTES}-byte limit"
        ));
    }
    Ok(encoded)
}

pub(crate) fn parser_build_digest() -> String {
    parser_build_digest_with_snapshot(include_bytes!("debug_snapshot.rs"))
}

fn parser_build_digest_with_snapshot(snapshot_source: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(PARSER_BUILD_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    for (path, source) in [
        (
            "ast.rs",
            include_bytes!("../../sema-core/src/ast.rs").as_slice(),
        ),
        (
            "lexer.rs",
            include_bytes!("../../sema-core/src/lexer.rs").as_slice(),
        ),
        (
            "lib.rs",
            include_bytes!("../../sema-core/src/lib.rs").as_slice(),
        ),
        (
            "math_ast.rs",
            include_bytes!("../../sema-core/src/math_ast.rs").as_slice(),
        ),
        (
            "parser/expr.rs",
            include_bytes!("../../sema-core/src/parser/expr.rs").as_slice(),
        ),
        (
            "parser/math.rs",
            include_bytes!("../../sema-core/src/parser/math.rs").as_slice(),
        ),
        (
            "parser/mod.rs",
            include_bytes!("../../sema-core/src/parser/mod.rs").as_slice(),
        ),
        (
            "span.rs",
            include_bytes!("../../sema-core/src/span.rs").as_slice(),
        ),
        (
            "token.rs",
            include_bytes!("../../sema-core/src/token.rs").as_slice(),
        ),
        ("runtime/debug_snapshot.rs", snapshot_source),
    ] {
        digest.update((path.len() as u64).to_be_bytes());
        digest.update(path.as_bytes());
        digest.update((source.len() as u64).to_be_bytes());
        digest.update(source);
    }
    digest_hex(digest.finalize())
}

fn encode_string_array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| format!("\"{}\"", json::escape(value)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(crate) fn source_set_digest(modules: &[(String, String)]) -> String {
    let mut modules = modules.to_vec();
    modules.sort();
    let mut digest = Sha256::new();
    digest.update(SOURCE_SET_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    for (module_id, source_id) in modules {
        update_digest_field(&mut digest, &module_id);
        update_digest_field(&mut digest, &source_id);
    }
    digest_hex(digest.finalize())
}

pub(crate) fn patch_lineage_digest(mode: PatchMode, ids: &[String]) -> String {
    let mut digest = Sha256::new();
    digest.update(PATCH_LINEAGE_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    let mode = match mode {
        PatchMode::Staged => "staged",
        PatchMode::Live => "live",
        PatchMode::Persistent => "persistent",
    };
    update_digest_field(&mut digest, mode);
    for id in ids {
        update_digest_field(&mut digest, id);
    }
    digest_hex(digest.finalize())
}

fn update_digest_field(digest: &mut Sha256, value: &str) {
    digest.update((value.len() as u64).to_be_bytes());
    digest.update(value.as_bytes());
}

fn summarize_declaration(
    declaration: &Decl,
    source: &str,
    source_id: &str,
) -> Result<DeclarationSummary, String> {
    let start = declaration.span.start as usize;
    let end = declaration.span.end as usize;
    if start > end
        || end > source.len()
        || !source.is_char_boundary(start)
        || !source.is_char_boundary(end)
    {
        return Err(format!(
            "source snapshot declaration has invalid byte span {}..{} for a {}-byte source",
            start,
            end,
            source.len()
        ));
    }
    let (kind, name) = declaration_identity(&declaration.kind);
    validate_label(&kind, 64, "declaration kind")?;
    validate_label(&name, MAX_DECLARATION_NAME_CHARS, "declaration name")?;
    Ok(DeclarationSummary {
        node_id: stable_declaration_node_id(
            source_id,
            &kind,
            &name,
            declaration.span.start,
            declaration.span.end,
            source,
        )?,
        kind,
        name,
        start: declaration.span.start,
        end: declaration.span.end,
    })
}

fn summarize_ast_nodes(
    module: &Module,
    source: &str,
    source_id: &str,
    declarations: &[DeclarationSummary],
) -> Result<Vec<AstNodeSummary>, String> {
    let mut collector = AstNodeCollector {
        source,
        source_id,
        nodes: Vec::new(),
    };
    for (declaration, summary) in module.decls.iter().zip(declarations) {
        collector.walk_decl(declaration, &summary.node_id)?;
    }
    Ok(collector.nodes)
}

struct AstNodeCollector<'a> {
    source: &'a str,
    source_id: &'a str,
    nodes: Vec<AstNodeSummary>,
}

impl AstNodeCollector<'_> {
    fn add(&mut self, parent_id: &str, kind: &'static str, span: Span) -> Result<String, String> {
        if self.nodes.len() >= MAX_AST_NODES_PER_SOURCE {
            return Err(format!(
                "source snapshot exceeds the {MAX_AST_NODES_PER_SOURCE}-AST-node per-source limit"
            ));
        }
        let node_id = stable_ast_node_id(
            self.source_id,
            parent_id,
            self.nodes.len(),
            kind,
            span.start,
            span.end,
            self.source,
        )?;
        self.nodes.push(AstNodeSummary {
            node_id: node_id.clone(),
            parent_id: parent_id.to_string(),
            kind,
            start: span.start,
            end: span.end,
        });
        Ok(node_id)
    }

    fn walk_decl(&mut self, declaration: &Decl, parent: &str) -> Result<(), String> {
        match &declaration.kind {
            DeclKind::Def(definition) | DeclKind::Provide(definition, _) => {
                self.walk_fn(definition, parent)?
            }
            DeclKind::Agent(agent) => self.walk_fn(&agent.callable, parent)?,
            DeclKind::Circuit(circuit) => self.walk_fn(&circuit.callable, parent)?,
            DeclKind::Struct(structure) => {
                for field in &structure.fields {
                    self.walk_field(field, parent)?;
                }
                self.walk_block(&structure.items, parent)?;
            }
            DeclKind::Enum(enumeration) => {
                for variant in &enumeration.variants {
                    for param in &variant.params {
                        if let Some(default) = &param.default {
                            self.walk_expr(default, parent)?;
                        }
                    }
                }
                self.walk_block(&enumeration.items, parent)?;
            }
            DeclKind::Trait(suite) | DeclKind::Suite(suite) => {
                if let Some(at) = &suite.at {
                    self.walk_expr(at, parent)?;
                }
                self.walk_block(&suite.body, parent)?;
            }
            DeclKind::Impl(implementation) => self.walk_block(&implementation.items, parent)?,
            DeclKind::Model { args, .. } => self.walk_call_args(args, parent)?,
            DeclKind::Test { body, .. } => self.walk_block(body, parent)?,
            DeclKind::Operator(operator) => {
                for param in &operator.params {
                    if let Some(default) = &param.default {
                        self.walk_expr(default, parent)?;
                    }
                }
                for effect in operator.effects.effects() {
                    for argument in &effect.args {
                        self.walk_expr(argument, parent)?;
                    }
                }
                if let Some(by) = &operator.by {
                    self.walk_expr(by, parent)?;
                }
                self.walk_block(&operator.body, parent)?;
            }
            DeclKind::Bridge(bridge) => self.walk_block(&bridge.items, parent)?,
            DeclKind::Equation(equation) => {
                for param in &equation.params {
                    if let Some(default) = &param.default {
                        self.walk_expr(default, parent)?;
                    }
                }
                for item in &equation.body {
                    self.walk_equation_item(item, parent)?;
                }
            }
            // A theorem body is an equation block, so the debugger walks it the
            // same way; only its parameter defaults and body items hold exprs.
            DeclKind::Theorem(theorem) => {
                for param in &theorem.params {
                    if let Some(default) = &param.default {
                        self.walk_expr(default, parent)?;
                    }
                }
                for item in &theorem.body {
                    self.walk_equation_item(item, parent)?;
                }
            }
            DeclKind::Stmt(statement) => self.walk_stmt(statement, parent)?,
            DeclKind::Import { .. } | DeclKind::Assure { .. } | DeclKind::PolicyAttach { .. } => {}
        }
        Ok(())
    }

    fn walk_fn(&mut self, definition: &FnDef, parent: &str) -> Result<(), String> {
        for decorator in &definition.decorators {
            if let Some(args) = &decorator.args {
                self.walk_call_args(args, parent)?;
            }
        }
        for param in &definition.params {
            if let Some(default) = &param.default {
                self.walk_expr(default, parent)?;
            }
        }
        for effect in definition.effects.effects() {
            for argument in &effect.args {
                self.walk_expr(argument, parent)?;
            }
        }
        if let Some(by) = &definition.by {
            self.walk_expr(by, parent)?;
        }
        self.walk_block(&definition.body, parent)
    }

    fn walk_field(
        &mut self,
        field: &sema_core::ast::FieldDecl,
        parent: &str,
    ) -> Result<(), String> {
        if let Some(where_) = &field.where_ {
            self.walk_expr(where_, parent)?;
        }
        if let Some(default) = &field.default {
            self.walk_expr(default, parent)?;
        }
        Ok(())
    }

    fn walk_block(&mut self, block: &Block, parent: &str) -> Result<(), String> {
        for statement in block {
            self.walk_stmt(statement, parent)?;
        }
        Ok(())
    }

    fn walk_stmt(&mut self, statement: &Stmt, parent: &str) -> Result<(), String> {
        let node = self.add(parent, "statement", statement.span)?;
        match &statement.kind {
            StmtKind::Expr(expression)
            | StmtKind::Yield(expression)
            | StmtKind::Require(expression)
            | StmtKind::Ensure(expression)
            | StmtKind::Invariant(expression)
            | StmtKind::Check(expression) => self.walk_expr(expression, &node)?,
            StmtKind::Assign { target, value, .. } => {
                if let AssignTarget::Expr(expression) = target {
                    self.walk_expr(expression, &node)?;
                }
                self.walk_expr(value, &node)?;
            }
            StmtKind::Return(expression) => {
                if let Some(expression) = expression {
                    self.walk_expr(expression, &node)?;
                }
            }
            StmtKind::If { arms, else_ } => {
                for (condition, body) in arms {
                    self.walk_expr(condition, &node)?;
                    self.walk_block(body, &node)?;
                }
                if let Some(body) = else_ {
                    self.walk_block(body, &node)?;
                }
            }
            StmtKind::While { cond, body } => {
                self.walk_expr(cond, &node)?;
                self.walk_block(body, &node)?;
            }
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                self.walk_expr(cond, &node)?;
                if let Some(max_iters) = max_iters {
                    self.walk_expr(max_iters, &node)?;
                }
                self.walk_block(body, &node)?;
            }
            StmtKind::For { iter, body, .. } => {
                self.walk_expr(iter, &node)?;
                self.walk_block(body, &node)?;
            }
            StmtKind::Match { scrutinee, arms } => {
                self.walk_expr(scrutinee, &node)?;
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.walk_expr(guard, &node)?;
                    }
                    self.walk_block(&arm.body, &node)?;
                }
            }
            StmtKind::With { head, body } => {
                match head {
                    WithHead::Policy(value)
                    | WithHead::Bind { value, .. }
                    | WithHead::Expr { value, .. } => self.walk_expr(value, &node)?,
                }
                self.walk_block(body, &node)?;
            }
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => {
                match head {
                    sema_core::ast::ExpectHead::Bind { value, .. }
                    | sema_core::ast::ExpectHead::Expr(value) => self.walk_expr(value, &node)?,
                }
                self.walk_block(body, &node)?;
                for arm in excepts {
                    self.walk_block(&arm.body, &node)?;
                }
            }
            StmtKind::Emit { args, .. } => self.walk_call_args(args, &node)?,
            StmtKind::Breakpoint { when } => {
                if let Some(when) = when {
                    self.walk_expr(when, &node)?;
                }
            }
            StmtKind::EquationBlock(items) => {
                for item in items {
                    self.walk_equation_item(item, &node)?;
                }
            }
            StmtKind::Field(field) => self.walk_field(field, &node)?,
            StmtKind::Def(definition) => self.walk_fn(definition, &node)?,
            StmtKind::Directive {
                args, kwargs, body, ..
            } => {
                for argument in args {
                    self.walk_expr(argument, &node)?;
                }
                for (_, value) in kwargs {
                    self.walk_expr(value, &node)?;
                }
                if let Some(body) = body {
                    self.walk_block(body, &node)?;
                }
            }
            StmtKind::Pass
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Sem { .. }
            | StmtKind::Foreign { .. } => {}
        }
        Ok(())
    }

    fn walk_call_args(&mut self, args: &CallArgs, parent: &str) -> Result<(), String> {
        for argument in &args.args {
            self.walk_expr(argument, parent)?;
        }
        for (_, argument) in &args.kwargs {
            self.walk_expr(argument, parent)?;
        }
        Ok(())
    }

    fn walk_expr(&mut self, expression: &Expr, parent: &str) -> Result<(), String> {
        let node = self.add(parent, "expression", expression.span)?;
        match &expression.kind {
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Expr { expr, .. } = part {
                        self.walk_expr(expr, &node)?;
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                for item in items {
                    self.walk_expr(item, &node)?;
                }
            }
            ExprKind::Dict(pairs) => {
                for (key, value) in pairs {
                    self.walk_expr(key, &node)?;
                    self.walk_expr(value, &node)?;
                }
            }
            ExprKind::Attr { obj, .. } => self.walk_expr(obj, &node)?,
            ExprKind::Index { obj, index } | ExprKind::SemIndex { obj, query: index } => {
                self.walk_expr(obj, &node)?;
                self.walk_expr(index, &node)?;
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                self.walk_expr(obj, &node)?;
                for part in [start, stop, step].into_iter().flatten() {
                    self.walk_expr(part, &node)?;
                }
            }
            ExprKind::Call { func, args } => {
                self.walk_expr(func, &node)?;
                self.walk_call_args(args, &node)?;
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::ParallelComprehension(expr)
            | ExprKind::Spawn(expr)
            | ExprKind::Spread(expr) => self.walk_expr(expr, &node)?,
            ExprKind::Binary { left, right, .. }
            | ExprKind::Tap {
                value: left,
                sink: right,
            }
            | ExprKind::Sim {
                left,
                right,
                with: _,
            } => {
                self.walk_expr(left, &node)?;
                self.walk_expr(right, &node)?;
                if let ExprKind::Sim { with, .. } = &expression.kind {
                    for (_, value) in with {
                        self.walk_expr(value, &node)?;
                    }
                }
            }
            ExprKind::Cond { then, cond, else_ } => {
                self.walk_expr(then, &node)?;
                self.walk_expr(cond, &node)?;
                self.walk_expr(else_, &node)?;
            }
            ExprKind::Is { value, .. } => self.walk_expr(value, &node)?,
            ExprKind::Lambda { params, body } => {
                for param in params {
                    if let Some(default) = &param.default {
                        self.walk_expr(default, &node)?;
                    }
                }
                self.walk_expr(body, &node)?;
            }
            ExprKind::Parallel {
                iterable,
                init,
                lambda,
                opts,
                ..
            } => {
                self.walk_expr(iterable, &node)?;
                if let Some(init) = init {
                    self.walk_expr(init, &node)?;
                }
                self.walk_expr(lambda, &node)?;
                for (key, value) in opts {
                    if key != "on_error" {
                        self.walk_expr(value, &node)?;
                    }
                }
            }
            ExprKind::Comprehension {
                key,
                value,
                iter,
                cond,
                ..
            } => {
                self.walk_expr(key, &node)?;
                if let Some(value) = value {
                    self.walk_expr(value, &node)?;
                }
                self.walk_expr(iter, &node)?;
                if let Some(cond) = cond {
                    self.walk_expr(cond, &node)?;
                }
            }
            ExprKind::Validate { value, body } => {
                self.walk_expr(value, &node)?;
                self.walk_block(body, &node)?;
            }
            ExprKind::Semantics(args) => self.walk_call_args(args, &node)?,
            ExprKind::Lit(_)
            | ExprKind::Name(_)
            | ExprKind::SqlString(_)
            | ExprKind::Inject { .. } => {}
        }
        Ok(())
    }

    fn walk_equation_item(&mut self, item: &EqItem, parent: &str) -> Result<(), String> {
        let node = self.add(parent, "equation.item", item.span)?;
        match &item.kind {
            EqItemKind::Define { params, expr, .. } => {
                if let Some(params) = params {
                    for param in params {
                        if let Some(default) = &param.default {
                            self.walk_expr(default, &node)?;
                        }
                    }
                }
                self.walk_math_expr(expr, &node)?;
            }
            EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                self.walk_math_expr(expr, &node)?
            }
        }
        Ok(())
    }

    fn walk_math_expr(&mut self, expression: &MathExpr, parent: &str) -> Result<(), String> {
        let node = self.add(parent, "equation.expression", expression.span)?;
        match &expression.kind {
            MathKind::Attr { obj, .. }
            | MathKind::Unary { expr: obj, .. }
            | MathKind::Abs(obj)
            | MathKind::Transpose(obj)
            | MathKind::Factorial(obj)
            | MathKind::Diff { target: obj, .. } => self.walk_math_expr(obj, &node)?,
            MathKind::Index { obj, index }
            | MathKind::Binary {
                left: obj,
                right: index,
                ..
            }
            | MathKind::Inner(obj, index)
            | MathKind::Range { lo: obj, hi: index }
            | MathKind::Interval { lo: obj, hi: index } => {
                self.walk_math_expr(obj, &node)?;
                self.walk_math_expr(index, &node)?;
            }
            MathKind::Call { func, args } => {
                self.walk_math_expr(func, &node)?;
                for argument in args {
                    self.walk_math_expr(argument, &node)?;
                }
            }
            MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
                for item in items {
                    self.walk_math_expr(item, &node)?;
                }
            }
            MathKind::SetBuilder { binder, pred } | MathKind::Quant { binder, pred, .. } => {
                self.walk_math_expr(&binder.domain, &node)?;
                self.walk_math_expr(pred, &node)?;
            }
            MathKind::Norm { expr, p } => {
                self.walk_math_expr(expr, &node)?;
                if let Some(p) = p {
                    self.walk_math_expr(p, &node)?;
                }
            }
            MathKind::BigOp { binder, body, .. } => {
                self.walk_math_expr(&binder.domain, &node)?;
                self.walk_math_expr(body, &node)?;
            }
            MathKind::Integral { lo, hi, body, .. } => {
                self.walk_math_expr(lo, &node)?;
                self.walk_math_expr(hi, &node)?;
                self.walk_math_expr(body, &node)?;
            }
            MathKind::Opt {
                binder,
                body,
                constraints,
                ..
            } => {
                if let Some(binder) = binder {
                    self.walk_math_expr(&binder.domain, &node)?;
                }
                self.walk_math_expr(body, &node)?;
                for constraint in constraints {
                    self.walk_math_expr(constraint, &node)?;
                }
            }
            MathKind::Limit { to, body, .. } => {
                self.walk_math_expr(to, &node)?;
                self.walk_math_expr(body, &node)?;
            }
            MathKind::Int(_)
            | MathKind::BigInt(_)
            | MathKind::Decimal(_)
            | MathKind::Bool(_)
            | MathKind::Str(_)
            | MathKind::Infinity
            | MathKind::Name(_) => {}
        }
        Ok(())
    }
}

fn declaration_identity(kind: &DeclKind) -> (String, String) {
    match kind {
        DeclKind::Import { module, .. } => ("import".into(), fallback(module.join("."), "import")),
        DeclKind::Def(definition) => ("def".into(), definition.name.clone()),
        DeclKind::Agent(agent) => ("agent".into(), agent.callable.name.clone()),
        DeclKind::Circuit(circuit) => ("circuit".into(), circuit.callable.name.clone()),
        DeclKind::Struct(structure) => ("struct".into(), structure.name.clone()),
        DeclKind::Enum(enumeration) => ("enum".into(), enumeration.name.clone()),
        DeclKind::Trait(trait_) => ("trait".into(), trait_.name.clone()),
        DeclKind::Impl(implementation) => (
            "impl".into(),
            implementation
                .trait_name
                .clone()
                .unwrap_or_else(|| render_type(&implementation.for_type)),
        ),
        DeclKind::Model { name, .. } => ("model".into(), name.clone()),
        DeclKind::Assure { grade } => ("assure".into(), grade.clone()),
        DeclKind::PolicyAttach { name } => ("policy.attach".into(), name.clone()),
        DeclKind::Test { name, .. } => ("test".into(), name.clone()),
        DeclKind::Operator(operator) => ("operator".into(), operator.op.clone()),
        DeclKind::Bridge(bridge) => ("bridge".into(), bridge.name.clone()),
        DeclKind::Suite(suite) => (
            fallback(suite.kw.as_str().to_string(), "suite"),
            fallback(suite.name.clone(), "suite"),
        ),
        DeclKind::Provide(definition, _) => ("provide".into(), definition.name.clone()),
        DeclKind::Equation(equation) => ("equation".into(), equation.name.clone()),
        DeclKind::Theorem(theorem) => ("theorem".into(), theorem.name.clone()),
        DeclKind::Stmt(_) => ("statement".into(), "<module>".into()),
    }
}

fn render_type(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            let name = path.join(".");
            if args.is_empty() {
                fallback(name, "type")
            } else {
                format!(
                    "{}[{}]",
                    fallback(name, "type"),
                    args.iter().map(render_type).collect::<Vec<_>>().join(",")
                )
            }
        }
        TypeKind::Union(items) => items.iter().map(render_type).collect::<Vec<_>>().join("|"),
        TypeKind::Tuple(items) => format!(
            "({})",
            items.iter().map(render_type).collect::<Vec<_>>().join(",")
        ),
        TypeKind::Fn { .. } => "<function>".into(),
        TypeKind::None => "None".into(),
    }
}

fn fallback(value: String, fallback: &str) -> String {
    if value.is_empty() {
        format!("<{fallback}>")
    } else {
        value
    }
}

fn validate_label(value: &str, max_chars: usize, label: &str) -> Result<(), String> {
    if value.is_empty() || value.chars().count() > max_chars || value.chars().any(char::is_control)
    {
        return Err(format!(
            "source snapshot {label} has an invalid length or character"
        ));
    }
    Ok(())
}

pub(crate) fn stable_source_id(module_id: &str, source: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"sema.source-id/v1\0");
    digest.update(module_id.as_bytes());
    digest.update([0]);
    digest.update(source.as_bytes());
    format!("{SOURCE_ID_PREFIX}{}", digest_hex(digest.finalize()))
}

pub(crate) fn stable_declaration_node_id(
    source_id: &str,
    kind: &str,
    name: &str,
    start: u32,
    end: u32,
    source: &str,
) -> Result<String, String> {
    let start_index = start as usize;
    let end_index = end as usize;
    if start_index > end_index
        || end_index > source.len()
        || !source.is_char_boundary(start_index)
        || !source.is_char_boundary(end_index)
    {
        return Err("cannot identify a declaration with an invalid UTF-8 byte span".into());
    }
    let mut digest = Sha256::new();
    digest.update(DECLARATION_NODE_ID_DOMAIN.as_bytes());
    digest.update([0]);
    for field in [
        source_id,
        kind,
        name,
        &start.to_string(),
        &end.to_string(),
        &source[start_index..end_index],
    ] {
        update_digest_field(&mut digest, field);
    }
    Ok(format!(
        "{DECLARATION_NODE_ID_PREFIX}{}",
        digest_hex(digest.finalize())
    ))
}

pub(crate) fn stable_ast_node_id(
    source_id: &str,
    parent_id: &str,
    ordinal: usize,
    kind: &str,
    start: u32,
    end: u32,
    source: &str,
) -> Result<String, String> {
    let start_index = start as usize;
    let end_index = end as usize;
    if start_index > end_index
        || end_index > source.len()
        || !source.is_char_boundary(start_index)
        || !source.is_char_boundary(end_index)
    {
        return Err("cannot identify an AST node with an invalid UTF-8 byte span".into());
    }
    let mut digest = Sha256::new();
    digest.update(AST_NODE_ID_DOMAIN.as_bytes());
    digest.update([0]);
    for field in [
        source_id,
        parent_id,
        &ordinal.to_string(),
        kind,
        &start.to_string(),
        &end.to_string(),
        &source[start_index..end_index],
    ] {
        update_digest_field(&mut digest, field);
    }
    Ok(format!(
        "{AST_NODE_ID_PREFIX}{}",
        digest_hex(digest.finalize())
    ))
}

fn declaration_ast_digest(sources: &[SourceSummary<'_>]) -> String {
    let mut entries = sources
        .iter()
        .map(|source| {
            (
                source.module_id,
                source.source_id.as_str(),
                source.origin.as_str(),
                source
                    .declarations
                    .iter()
                    .map(|declaration| declaration.node_id.as_str())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.0.cmp(right.0).then(left.1.cmp(right.1)));
    let mut digest = Sha256::new();
    digest.update(DECLARATION_AST_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    for (module_id, source_id, origin, node_ids) in entries {
        update_digest_field(&mut digest, module_id);
        update_digest_field(&mut digest, source_id);
        update_digest_field(&mut digest, origin);
        for node_id in node_ids {
            update_digest_field(&mut digest, node_id);
        }
    }
    digest_hex(digest.finalize())
}

fn ast_node_digest(sources: &[SourceSummary<'_>]) -> String {
    ast_node_digest_fields(
        &sources
            .iter()
            .map(|source| {
                (
                    source.module_id.to_string(),
                    source.source_id.clone(),
                    source
                        .ast_nodes
                        .iter()
                        .map(|node| node.node_id.clone())
                        .collect(),
                )
            })
            .collect::<Vec<_>>(),
    )
}

pub(crate) fn ast_node_digest_fields(sources: &[(String, String, Vec<String>)]) -> String {
    let mut entries = sources.to_vec();
    entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut digest = Sha256::new();
    digest.update(AST_NODE_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    for (module_id, source_id, node_ids) in entries {
        update_digest_field(&mut digest, &module_id);
        update_digest_field(&mut digest, &source_id);
        for node_id in node_ids {
            update_digest_field(&mut digest, &node_id);
        }
    }
    digest_hex(digest.finalize())
}

pub(crate) fn declaration_ast_digest_fields(
    sources: &[(String, String, String, Vec<String>)],
) -> String {
    let mut entries = sources.to_vec();
    entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    let mut digest = Sha256::new();
    digest.update(DECLARATION_AST_DIGEST_DOMAIN.as_bytes());
    digest.update([0]);
    for (module_id, source_id, origin, node_ids) in entries {
        update_digest_field(&mut digest, &module_id);
        update_digest_field(&mut digest, &source_id);
        update_digest_field(&mut digest, &origin);
        for node_id in node_ids {
            update_digest_field(&mut digest, &node_id);
        }
    }
    digest_hex(digest.finalize())
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    digest_hex(Sha256::digest(bytes))
}

fn digest_hex(digest: impl AsRef<[u8]>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn write_new_file(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("cannot create {label} {}: {error}", path.display()))?;
    secure_file(&file, path)?;
    file.write_all(bytes)
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("cannot persist {label} {}: {error}", path.display()))
}

#[cfg(unix)]
fn sync_snapshot_directory(path: &Path) -> Result<(), String> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            format!(
                "cannot sync source snapshot directory {}: {error}",
                path.display()
            )
        })
}

#[cfg(not(unix))]
fn sync_snapshot_directory(_path: &Path) -> Result<(), String> {
    // Rust does not expose a portable, race-free directory fsync. Individual
    // files are still sync_all'd and Windows publication closes every handle
    // before the atomic directory rename.
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use sema_core::ast::{Decl, DeclKind, Membrane, Stmt, StmtKind};
    use sema_core::parser;

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn run_dir(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sema-source-snapshot-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn writes_content_addressed_sources_and_declaration_spans_once() {
        let run_dir = run_dir("valid");
        let source = "def twice(x):\n    return x * 2\n".to_string();
        let module = parser::parse(&source).unwrap();
        let expression_span = match &module.decls[0].kind {
            DeclKind::Def(definition) => match &definition.body[0].kind {
                StmtKind::Return(Some(expression)) => expression.span,
                other => panic!("expected return expression, got {other:?}"),
            },
            other => panic!("expected function definition, got {other:?}"),
        };
        let pin = write_source_snapshot(
            &run_dir,
            "run-fixture",
            &[("main".into(), source.clone(), module)],
        )
        .unwrap();
        let index = fs::read_to_string(run_dir.join(SOURCE_INDEX_PATH)).unwrap();
        assert_eq!(pin.digest, sha256_hex(index.as_bytes()));
        assert!(pin
            .execution_provenance
            .contains("\"source_fidelity\":\"immutable_original\""));
        assert!(pin
            .execution_provenance
            .contains("\"base_ast\":{\"availability\":\"unavailable_no_canonical_serialization\""));
        assert!(pin
            .execution_provenance
            .contains("\"declaration_ast\":{\"availability\":\"pinned_top_level\""));
        assert!(pin
            .execution_provenance
            .contains("\"ast_nodes\":{\"availability\":\"pinned_nested\""));
        assert!(index.contains("\"module_id\":\"main\""));
        assert!(index.contains("\"kind\":\"def\",\"name\":\"twice\""));
        assert!(index.contains("\"declaration_ast_sha256\":"));
        assert!(index.contains("\"node_id\":\"node-"));
        assert!(index.contains("\"ast_node_sha256\":"));
        assert!(index.contains("\"node_id\":\"ast-"));
        assert!(index.contains("\"kind\":\"statement\""));
        assert!(index.contains("\"kind\":\"expression\""));
        let source_id = index
            .split("\"source_id\":\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let link = pin
            .node_links
            .get("main", expression_span)
            .expect("captured expression link");
        assert_eq!(link.source_id, source_id);
        assert!(index.contains(&format!("\"node_id\":\"{}\"", link.node_id)));
        assert_eq!(
            fs::read_to_string(run_dir.join(format!("sources/{source_id}.sema"))).unwrap(),
            source
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(
                fs::metadata(run_dir.join("sources"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            for path in [
                run_dir.join(SOURCE_INDEX_PATH),
                run_dir.join(format!("sources/{source_id}.sema")),
            ] {
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        assert!(write_source_snapshot(
            &run_dir,
            "run-fixture",
            &[(
                "main".into(),
                source.clone(),
                parser::parse(&source).unwrap()
            )],
        )
        .unwrap_err()
        .contains("cannot create source snapshot directory"));
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn ambiguous_expression_spans_never_resolve_to_a_guessed_node() {
        let summaries = [SourceSummary {
            source_id: format!("{SOURCE_ID_PREFIX}{}", "1".repeat(64)),
            module_id: "main",
            source: "value",
            digest: "2".repeat(64),
            origin: "file".into(),
            declarations: Vec::new(),
            ast_nodes: vec![
                AstNodeSummary {
                    node_id: format!("{AST_NODE_ID_PREFIX}{}", "3".repeat(64)),
                    parent_id: format!("{DECLARATION_NODE_ID_PREFIX}{}", "4".repeat(64)),
                    kind: "expression",
                    start: 0,
                    end: 5,
                },
                AstNodeSummary {
                    node_id: format!("{AST_NODE_ID_PREFIX}{}", "5".repeat(64)),
                    parent_id: format!("{DECLARATION_NODE_ID_PREFIX}{}", "6".repeat(64)),
                    kind: "expression",
                    start: 0,
                    end: 5,
                },
            ],
        }];
        assert!(source_node_links(&summaries, PatchMode::Staged)
            .get("main", Span { start: 0, end: 5 })
            .is_none());
    }

    #[test]
    fn mutable_patch_modes_disable_span_only_runtime_links() {
        let summaries = [SourceSummary {
            source_id: format!("{SOURCE_ID_PREFIX}{}", "1".repeat(64)),
            module_id: "main",
            source: "value",
            digest: "2".repeat(64),
            origin: "file".into(),
            declarations: Vec::new(),
            ast_nodes: vec![AstNodeSummary {
                node_id: format!("{AST_NODE_ID_PREFIX}{}", "3".repeat(64)),
                parent_id: format!("{DECLARATION_NODE_ID_PREFIX}{}", "4".repeat(64)),
                kind: "expression",
                start: 0,
                end: 5,
            }],
        }];
        for mode in [PatchMode::Live, PatchMode::Persistent] {
            assert!(source_node_links(&summaries, mode)
                .get("main", Span { start: 0, end: 5 })
                .is_none());
        }
    }

    #[test]
    fn parser_build_digest_binds_the_runtime_ast_index_producer() {
        assert_ne!(
            parser_build_digest(),
            parser_build_digest_with_snapshot(b"mutated AST-index producer")
        );
    }

    #[test]
    fn nested_statement_expression_and_equation_ids_are_deterministic() {
        let first = run_dir("nested-first");
        let second = run_dir("nested-second");
        let source = "equation probe(x: f64) -> any:\n    return x ^ 2 + 1\n\ndef main() -> any !{}:\n    return probe(2.0)\n".to_string();
        let modules = &[(
            "main".into(),
            source.clone(),
            parser::parse(&source).unwrap(),
        )];
        write_source_snapshot(&first, "run-fixture", modules).unwrap();
        write_source_snapshot(&second, "run-fixture", modules).unwrap();
        let first_index = fs::read_to_string(first.join(SOURCE_INDEX_PATH)).unwrap();
        let second_index = fs::read_to_string(second.join(SOURCE_INDEX_PATH)).unwrap();
        assert_eq!(first_index, second_index);
        for kind in [
            "statement",
            "expression",
            "equation.item",
            "equation.expression",
        ] {
            assert!(first_index.contains(&format!("\"kind\":\"{kind}\"")));
        }
        fs::remove_dir_all(first).unwrap();
        fs::remove_dir_all(second).unwrap();
    }

    #[test]
    fn rejects_file_aggregate_and_declaration_limits_before_writing() {
        let run_dir = run_dir("bounds");
        let source = "x".repeat(MAX_SNAPSHOT_SOURCE_BYTES as usize + 1);
        let error = write_source_snapshot(
            &run_dir,
            "run-fixture",
            &[("main".into(), source, Module { decls: Vec::new() })],
        )
        .unwrap_err();
        assert!(error.contains("file limit"), "{error}");
        assert!(!run_dir.join("sources").exists());

        let aggregate = (0..9)
            .map(|index| {
                (
                    format!("module_{index}"),
                    "x".repeat(1024 * 1024),
                    Module { decls: Vec::new() },
                )
            })
            .collect::<Vec<_>>();
        let error = write_source_snapshot(&run_dir, "run-fixture", &aggregate).unwrap_err();
        assert!(error.contains("aggregate limit"), "{error}");
        assert!(!run_dir.join("sources").exists());

        let statement = Decl {
            span: sema_core::span::Span::dummy(),
            kind: DeclKind::Stmt(Stmt {
                span: sema_core::span::Span::dummy(),
                kind: StmtKind::Pass,
            }),
            pub_binding: false,
        };
        let module = Module {
            decls: vec![statement; MAX_DECLARATIONS_PER_SOURCE + 1],
        };
        let error = write_source_snapshot(
            &run_dir,
            "run-fixture",
            &[("main".into(), String::new(), module)],
        )
        .unwrap_err();
        assert!(error.contains("declaration limit"), "{error}");
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn rejects_oversized_index_during_exact_preflight_before_writing() {
        let run_dir = run_dir("index-preflight");
        let declaration = Decl {
            span: sema_core::span::Span::dummy(),
            kind: DeclKind::Import {
                pub_: false,
                module: vec!["x".repeat(MAX_DECLARATION_NAME_CHARS)],
                names: None,
                alias: None,
                membrane: Membrane::Plain,
            },
            pub_binding: false,
        };
        let stdlib_declarations = crate::stdlib::STDLIB
            .iter()
            .map(|(_, source)| parser::parse(source).unwrap().decls.len())
            .sum::<usize>();
        let available = MAX_SNAPSHOT_DECLARATIONS - stdlib_declarations;
        let modules = (0..4)
            .map(|index| {
                let declarations = available / 4 + usize::from(index < available % 4);
                (
                    format!("module_{index}"),
                    String::new(),
                    Module {
                        decls: vec![declaration.clone(); declarations],
                    },
                )
            })
            .collect::<Vec<_>>();
        let error = write_source_snapshot(&run_dir, "run-fixture", &modules).unwrap_err();
        assert!(
            error.contains("index exceeds") || error.contains("JSON index limit"),
            "{error}"
        );
        assert!(!run_dir.join("sources").exists());
        fs::remove_dir_all(run_dir).unwrap();
    }

    #[test]
    fn classifies_noncanonical_stdlib_shadow_without_omitting_the_catalog() {
        let run_dir = run_dir("stdlib-shadow");
        let source = "def custom():\n    return 1\n".to_string();
        let module = parser::parse(&source).unwrap();
        let pin = write_source_snapshot(
            &run_dir,
            "run-fixture",
            &[("collections".into(), source, module)],
        )
        .unwrap();
        assert!(pin
            .execution_provenance
            .contains("\"shadowed_module_ids\":[\"collections\"]"));
        for (module, _) in crate::stdlib::STDLIB {
            assert!(pin.execution_provenance.contains(&format!("\"{module}\"")));
        }
        fs::remove_dir_all(run_dir).unwrap();
    }
}
