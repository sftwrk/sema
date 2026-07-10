//! Immutable, bounded source and declaration snapshots for one run.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use sema_core::ast::{Decl, DeclKind, Module, Type, TypeKind};
use sha2::{Digest, Sha256};

use crate::journal::{create_new_private_directory, secure_directory, secure_file};
use crate::json;

pub(crate) const SOURCE_SNAPSHOT_SCHEMA: &str = "sema.source-snapshot/v2";
pub(crate) const EXECUTION_PROVENANCE_SCHEMA: &str = "sema.execution-provenance/v1";
pub(crate) const SOURCE_SET_DIGEST_DOMAIN: &str = "sema.source-set/v1";
pub(crate) const PATCH_LINEAGE_DIGEST_DOMAIN: &str = "sema.patch-lineage-ids/v1";
pub(crate) const SOURCE_INDEX_PATH: &str = "sources/index.json";
pub(crate) const SOURCE_ID_PREFIX: &str = "source-";
pub(crate) const MAX_SNAPSHOT_SOURCES: usize = 1_024;
pub(crate) const MAX_SNAPSHOT_SOURCE_BYTES: u64 = 1_048_576;
pub(crate) const MAX_SNAPSHOT_TOTAL_BYTES: u64 = 8_388_608;
pub(crate) const MAX_DECLARATIONS_PER_SOURCE: usize = 4_096;
/// Keeps the complete index below the shared 100,000-member JSON decoder cap,
/// even with the maximum 1,024 source entries.
pub(crate) const MAX_SNAPSHOT_DECLARATIONS: usize = 15_000;
pub(crate) const MAX_SOURCE_INDEX_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_MODULE_ID_CHARS: usize = 512;
pub(crate) const MAX_DECLARATION_NAME_CHARS: usize = 512;
pub(crate) const MAX_PATCH_LINEAGE_IDS: usize = 1_024;
pub(crate) const MAX_PATCH_LINEAGE_ID_CHARS: usize = 128;
pub(crate) const MAX_PROVENANCE_STDLIB_LABEL_BYTES: usize = 16 * 1024;
pub(crate) const MAX_PROVENANCE_PATCH_ID_BYTES: usize = 32 * 1024;
pub(crate) const MAX_EXECUTION_PROVENANCE_BYTES: usize = 48 * 1024;
pub(crate) const PARSER_VERSION_REASON: &str =
    "sema-core does not export parser build-version metadata";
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
}

struct DeclarationSummary {
    kind: String,
    name: String,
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
        let declarations = module
            .decls
            .iter()
            .map(|declaration| summarize_declaration(declaration, source))
            .collect::<Result<Vec<_>, _>>()?;
        let digest = sha256_hex(source.as_bytes());
        let source_id = stable_source_id(module_id, source);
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
        });
    }

    validate_origins(modules, request)?;
    validate_stdlib_sets(&summaries, request.embedded_stdlib, request.shadowed_stdlib)?;
    validate_patch_ids(request.active_patch_ids, request.patch_mode)?;
    let index_bytes = preflight_index_bytes(run_id, &summaries, total_bytes, declaration_count)?;
    if index_bytes > MAX_SOURCE_INDEX_BYTES as usize {
        return Err(format!(
            "source snapshot index exceeds the {MAX_SOURCE_INDEX_BYTES}-byte limit"
        ));
    }
    let execution_provenance = encode_execution_provenance(request, &summaries)?;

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
            index_bytes,
        )?;
        let index_path = sources_dir.join("index.json");
        write_new_file(&index_path, &index, "source snapshot index")?;
        sync_snapshot_directory(&sources_dir)?;
        Ok(SourceSnapshotPin {
            digest: sha256_hex(&index),
            bytes: index.len() as u64,
            execution_provenance,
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
        if let Some((_, existing, _)) = complete
            .iter()
            .find(|(existing_id, _, _)| existing_id == module_id)
        {
            if existing == source {
                embedded.push((*module_id).to_string());
            } else {
                shadowed.push((*module_id).to_string());
            }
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
    capacity: usize,
) -> Result<Vec<u8>, String> {
    let mut encoded = String::with_capacity(capacity);
    write_index(
        &mut encoded,
        run_id,
        sources,
        total_bytes,
        declaration_count,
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
) -> Result<usize, String> {
    let mut counter = IndexCounter { bytes: 0 };
    write_index(
        &mut counter,
        run_id,
        sources,
        total_bytes,
        declaration_count,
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
) -> fmt::Result {
    write!(
        output,
        "{{\"schema\":\"{SOURCE_SNAPSHOT_SCHEMA}\",\"run_id\":\"{}\",\"source_count\":{},\"total_bytes\":{total_bytes},\"declaration_count\":{declaration_count},\"sources\":[",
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
                "{{\"kind\":\"{}\",\"name\":\"{}\",\"span\":{{\"start\":{},\"end\":{}}}}}",
                json::escape(&declaration.kind),
                json::escape(&declaration.name),
                declaration.start,
                declaration.end,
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
            let canonical_content = source.source == *canonical_source;
            if (label == "embedded") != canonical_content {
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
    let encoded = format!(
        "{{\"schema\":\"{EXECUTION_PROVENANCE_SCHEMA}\",\"capture_phase\":\"after_persistent_patch_replay_before_module_top_level\",\"source_fidelity\":\"immutable_original\",\"runtime_implementation\":\"sema-runtime\",\"runtime_version\":\"{}\",\"parser\":{{\"implementation\":\"sema-core\",\"version_availability\":\"unavailable\",\"version\":null,\"reason\":\"{PARSER_VERSION_REASON}\"}},\"stdlib\":{{\"status\":\"canonical_embedded_content_or_explicit_shadow\",\"embedded_module_ids\":{},\"shadowed_module_ids\":{}}},\"source_set\":{{\"availability\":\"pinned\",\"algorithm\":\"sha256\",\"domain\":\"{SOURCE_SET_DIGEST_DOMAIN}\",\"sha256\":\"{source_set_digest}\"}},\"base_ast\":{{\"availability\":\"unavailable_no_canonical_serialization\",\"algorithm\":\"none\",\"domain\":\"none\",\"sha256\":null,\"reason\":\"{BASE_AST_REASON}\"}},\"effective_ast\":{{\"availability\":\"{effective_availability}\",\"algorithm\":\"none\",\"domain\":\"none\",\"sha256\":null,\"reason\":\"{}\"}},\"patch_lineage\":{{\"availability\":\"{patch_availability}\",\"algorithm\":\"sha256\",\"domain\":\"{PATCH_LINEAGE_DIGEST_DOMAIN}\",\"sha256\":\"{patch_digest}\",\"count\":{},\"patch_ids\":{},\"mutable_after_publication\":{mutable},\"reason\":\"{}\"}}}}",
        json::escape(runtime_version),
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

fn summarize_declaration(declaration: &Decl, source: &str) -> Result<DeclarationSummary, String> {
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
        kind,
        name,
        start: declaration.span.start,
        end: declaration.span.end,
    })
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
            fallback(suite.kw.clone(), "suite"),
            fallback(suite.name.clone(), "suite"),
        ),
        DeclKind::Provide(definition) => ("provide".into(), definition.name.clone()),
        DeclKind::Equation(equation) => ("equation".into(), equation.name.clone()),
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

    use sema_core::ast::{Decl, DeclKind, Stmt, StmtKind};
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
        assert!(index.contains("\"module_id\":\"main\""));
        assert!(index.contains("\"kind\":\"def\",\"name\":\"twice\""));
        let source_id = index
            .split("\"source_id\":\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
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
                membrane: String::new(),
            },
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
        assert!(error.contains("index exceeds"), "{error}");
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
