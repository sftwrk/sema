//! Canonical lint rules consume this snapshot's binding identities and source maps.
use super::*;

pub(super) struct LintOverride {
    select: Option<Vec<String>>,
    ignore: Option<Vec<String>>,
    deny_warnings: bool,
}
impl LintOverride {
    pub(super) fn apply(
        &self,
        options: &mut sema_runtime::lint::LintOptions,
    ) -> Result<(), String> {
        options.enabled = true;
        if let Some(select) = &self.select {
            options.select = Some(select.clone());
        }
        if let Some(ignore) = &self.ignore {
            options.ignore = ignore.clone();
        }
        options.ignore.sort();
        options.ignore.dedup();
        options.enforce |= self.deny_warnings;
        options
            .validate()
            .map_err(|error| format!("LINT001: {error}"))
    }
}

pub fn lint_rules() -> Value {
    use sema_runtime::lint::{self, LintSeverity, RulePhase};
    json!({"schema":"sema.lint-rules/v1","rules":lint::rules().iter().map(|rule|json!({
        "code":rule.code,"category":rule.category,"phase":if rule.phase==RulePhase::Static {"static"}else{"dynamic"},
        "severity":if rule.default_severity==LintSeverity::Warning {"warning"}else{"advice"},
        "summary":rule.summary,"help":lint::rule_help(rule.code),"fixable":rule.fixable,
    })).collect::<Vec<_>>()})
}

pub(super) fn lint_settings(options: &sema_runtime::lint::LintOptions) -> Value {
    use sema_runtime::lint::{DocumentationProfile, LintPreset};
    let mut value = json!({"enabled":options.enabled,"enforce":options.enforce,"ignore":options.ignore,
        "preset":match options.preset {LintPreset::Standard=>"standard",LintPreset::Strict=>"strict",LintPreset::Minimal=>"minimal"},
        "documentationProfile":if options.documentation_profile==DocumentationProfile::Strict {"strict"}else{"standard"},
        "maxComplexity":options.max_complexity,"maxFunctionLines":options.max_function_lines,"maxParameters":options.max_parameters,
        "repeatedStrings":options.repeated_strings,"runtimeCallThreshold":options.runtime_call_threshold});
    if let Some(select) = &options.select {
        value["select"] = json!(select);
    }
    value
}

impl Snapshot {
    pub(super) fn refresh_lint(&mut self) {
        use sema_runtime::lint::{self, BindingKind, BindingUseFact};
        self.lint_records.clear();
        if !self.lint_options.enabled {
            return;
        }
        let reads: BTreeSet<_> = self
            .uses
            .iter()
            .filter(|u| u.read && !u.declaration)
            .filter_map(|u| u.binding)
            .collect();
        let mapped = !self
            .limitations
            .iter()
            .any(|s| s.contains("Unmapped") || s.contains("unsupported"));
        for (module, data) in self.modules.iter().enumerate() {
            if !matches!(data.source.kind, "project" | "test") {
                continue;
            }
            let Some(ast) = &data.source.module else {
                continue;
            };
            let complete = self.complete
                && mapped
                && !self.unresolved.iter().any(|u| u["uri"] == data.uri)
                && !self
                    .diagnostics
                    .iter()
                    .any(|d| d["uri"] == data.uri && d["severity"] == 1)
                && !ast.decls.iter().any(|d| {
                    matches!(
                        d.kind,
                        DeclKind::Agent(_) | DeclKind::Bridge(_) | DeclKind::Suite(_)
                    )
                });
            let facts: Vec<_> = self
                .symbols
                .iter()
                .enumerate()
                .filter(|(_, s)| s.module == module)
                .filter_map(|(id, s)| {
                    let kind = if s.kind == 3 {
                        BindingKind::Import
                    } else if s.parameter {
                        BindingKind::Parameter
                    } else if s.kind == 13 {
                        BindingKind::Local
                    } else {
                        return None;
                    };
                    let proven_owner = s
                        .owner
                        .is_none_or(|owner| self.symbols[owner].inferred.is_some());
                    Some(BindingUseFact {
                        name: s.name.clone(),
                        span: s.selection,
                        kind,
                        read: reads.contains(&id),
                        public: s.public
                            || (s.parameter
                                && s.owner.is_some_and(|owner| self.symbols[owner].public)),
                        complete: complete && !s.ambiguous && (s.kind == 3 || proven_owner),
                    })
                })
                .collect();
            self.lint_records.extend(
                lint::lint_module_with_facts(&data.source.text, ast, &self.lint_options, &facts)
                    .into_iter()
                    .map(|finding| (module, finding)),
            );
        }
    }
    pub(super) fn lint_json(
        &self,
        module: usize,
        finding: &sema_runtime::lint::LintDiagnostic,
    ) -> Value {
        use sema_runtime::lint::LintSeverity;
        let data = &self.modules[module];
        let hash = data
            .source_hash
            .get_or_init(|| project_key(&data.source.text));
        let mut diagnostic = json!({"uri":data.uri,"range":data.range(finding.span),"code":finding.code,"source":"sema-lint","message":finding.message,
            "severity":if self.lint_options.enforces(finding) {1}else if finding.severity==LintSeverity::Warning {2}else{4},
            "data":{"generation":self.generation,"sourceHash":hash}});
        if let Some(help) = &finding.help {
            diagnostic["help"] = json!(help);
        }
        if let Some(fix) = &finding.fix {
            diagnostic["fix"] = json!({"title":fix.title,"edits":fix.edits.iter().map(|edit|json!({"range":data.range(edit.span),"newText":edit.replacement})).collect::<Vec<_>>()});
        }
        diagnostic
    }
}

impl Workspace {
    pub(super) fn version_diagnostic(&self, diagnostic: &mut Value) {
        let version = diagnostic["uri"]
            .as_str()
            .and_then(|uri| self.versions.get(uri))
            .copied();
        if let Some(version) = version {
            diagnostic["data"]["version"] = json!(version);
        }
    }
    pub(super) fn versioned_graph(&self, mut graph: Value) -> Value {
        if let Some(diagnostics) = graph["lintDiagnostics"].as_array_mut() {
            for diagnostic in diagnostics {
                self.version_diagnostic(diagnostic);
            }
        }
        graph
    }
    pub fn code_actions(
        &self,
        params: &Value,
        docs: &std::collections::HashMap<String, String>,
        include_nonfatal: bool,
    ) -> Value {
        let Some(uri) = params["textDocument"]["uri"].as_str() else {
            return json!([]);
        };
        let Some(snapshot) = self.snapshot(params) else {
            return json!([]);
        };
        let Some(module) = snapshot.modules.iter().position(|m| m.uri == uri) else {
            return json!([]);
        };
        let data = &snapshot.modules[module];
        if !matches!(data.source.kind, "project" | "test") {
            return json!([]);
        }
        let version = self.versions.get(uri).copied();
        if let Some(text) = docs.get(uri) {
            if version.is_none() || text.as_str() != data.source.text.as_ref() {
                return json!([]);
            }
        } else if data
            .source
            .path
            .as_ref()
            .and_then(|path| sema_runtime::loader::static_source_text(&snapshot.root, path).ok())
            .as_deref()
            != Some(data.source.text.as_ref())
        {
            return json!([]);
        }
        let hash = data
            .source_hash
            .get_or_init(|| project_key(&data.source.text));
        if params["context"]["diagnostics"]
            .as_array()
            .is_some_and(|items| {
                items.iter().filter(|d| d["code"] == "FMT001").any(|d| {
                    d["data"]["sourceHash"].as_str() != Some(hash.as_str())
                        || (version.is_some() && d["data"]["version"].as_i64() != version)
                })
            })
        {
            return json!([]);
        }
        let start = params["range"]["start"]["line"].as_u64().unwrap_or(0);
        let end = params["range"]["end"]["line"].as_u64().unwrap_or(start);
        let mut actions = Vec::new();
        for (owner, finding) in &snapshot.lint_records {
            if *owner != module || finding.code != "FMT001" {
                continue;
            }
            if !include_nonfatal && !snapshot.lint_options.enforces(finding) {
                continue;
            }
            let mut diagnostic = snapshot.lint_json(module, finding);
            let line = diagnostic["range"]["start"]["line"].as_u64().unwrap_or(0);
            if line < start || line > end {
                continue;
            }
            if sema_runtime::lint::apply_safe_fixes(
                &data.source.text,
                std::slice::from_ref(finding),
            )
            .is_err()
            {
                continue;
            }
            let Some(fix) = &finding.fix else {
                continue;
            };
            self.version_diagnostic(&mut diagnostic);
            actions.push(json!({"title":fix.title,"kind":"quickfix","isPreferred":true,"diagnostics":[diagnostic],
                "edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":version},"edits":fix.edits.iter().map(|edit|json!({"range":data.range(edit.span),"newText":edit.replacement})).collect::<Vec<_>>()}]}}));
        }
        json!(actions)
    }
}

pub fn lint_project(
    root: &Path,
    fix: bool,
    select: Option<&[String]>,
    ignore: Option<&[String]>,
    deny_warnings: bool,
) -> Result<Value, String> {
    let metadata = std::fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("lint root must be a real project/workspace directory".into());
    }
    let root = std::fs::canonicalize(root).map_err(|e| e.to_string())?;
    let mut workspace = Workspace {
        lint_override: Some(LintOverride {
            select: select.map(<[String]>::to_vec),
            ignore: ignore.map(<[String]>::to_vec),
            deny_warnings,
        }),
        ..Default::default()
    };
    workspace.add_root(&root);
    workspace.ensure(&Value::Null, &Default::default(), true);
    let mut fixed_files = Vec::new();
    let mut recovery_files = Vec::new();
    let admitted = !workspace.roots.is_empty()
        && workspace.failures.is_empty()
        && workspace.snapshots.len() == workspace.roots.len()
        && workspace.snapshots.values().all(|s| s.complete);
    if fix && admitted {
        let mut changes = Vec::new();
        for (root, snapshot) in &workspace.snapshots {
            for (module, data) in snapshot.modules.iter().enumerate() {
                if !matches!(data.source.kind, "project" | "test") {
                    continue;
                }
                let findings: Vec<_> = snapshot
                    .lint_records
                    .iter()
                    .filter(|(owner, d)| *owner == module && d.code == "FMT001" && d.fix.is_some())
                    .map(|(_, d)| d.clone())
                    .collect();
                if findings.is_empty() {
                    continue;
                }
                let replacement =
                    sema_runtime::lint::apply_safe_fixes(&data.source.text, &findings)?;
                if replacement == data.source.text.as_ref() {
                    continue;
                }
                let path = data
                    .source
                    .path
                    .as_ref()
                    .ok_or("fix target has no physical source")?;
                if sema_runtime::loader::static_source_text(root, path)?.as_str()
                    != data.source.text.as_ref()
                {
                    return Err(format!("source changed before fix: {}", path.display()));
                }
                changes.push((
                    root.clone(),
                    path.clone(),
                    data.source.text.clone(),
                    replacement,
                ));
            }
        }
        for (root, path, expected, replacement) in changes {
            let recovery =
                sema_runtime::loader::replace_static_source(&root, &path, &expected, &replacement)
                    .map_err(|error| {
                        format!(
                            "{error}; already updated files: {}; preserved originals: {}",
                            fixed_files.join(", "),
                            recovery_files.join(", ")
                        )
                    })?;
            recovery_files.push(file_uri(&recovery));
            let uri = file_uri(&path);
            workspace.invalidate(Some(&uri));
            fixed_files.push(uri);
        }
        workspace.ensure(&Value::Null, &Default::default(), true);
    }
    let diagnostics = workspace.diagnostics(true);
    let complete = !workspace.roots.is_empty()
        && workspace.failures.is_empty()
        && workspace.snapshots.len() == workspace.roots.len()
        && workspace.snapshots.values().all(|s| s.complete);
    let projects:Vec<_>=workspace.snapshots.values().map(|s|json!({"id":s.project,"uri":s.project,"name":s.package,"lintSettings":lint_settings(&s.lint_options)})).collect();
    let limitations: BTreeSet<_> = workspace
        .snapshots
        .values()
        .flat_map(|s| s.limitations.iter().cloned())
        .collect();
    let valid = complete && !diagnostics.iter().any(|d| d["severity"] == 1);
    Ok(
        json!({"schema":"sema.lint/v1","complete":complete,"valid":valid,"diagnostics":diagnostics,"fixedFiles":fixed_files,
        "recoveryFiles":recovery_files,"fixRequested":fix,"fixRefused":fix && !admitted,
        "projects":projects,"rules":lint_rules()["rules"],"analysis":"static-only",
        "enforced":workspace.snapshots.values().any(|s|s.lint_options.enforce),
        "notEvaluatedRules":sema_runtime::lint::rules().iter().filter(|rule|rule.phase==sema_runtime::lint::RulePhase::Dynamic).map(|rule|rule.code).collect::<Vec<_>>(),
        "limitations":limitations}),
    )
}
