//! Real implementations of the effect namespaces (§3.6) — `path`, `fs`, `env`,
//! `memory`, `proc`, `net`, `code`, `ui`. These replace the tier-0 stubs that
//! journaled an effect and returned a default; each now performs the actual
//! operation with the Rust standard library. Effects remain journaled for
//! observability; function rows are checked at entry, and network, filesystem,
//! database, and foreign resources receive a second scope-aware gate.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use sema_core::span::Span;

use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{
    run_bounded, run_bounded_sandboxed, ChildError, ChildErrorKind, DEFAULT_COMMAND_LIMITS,
};
use crate::value::Value;

fn s(args: &[Value], i: usize) -> String {
    args.get(i).map(Value::text).unwrap_or_default()
}

fn dict(pairs: Vec<(&str, Value)>) -> Value {
    let mut m = BTreeMap::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::dict(m)
}
const MAX_CSV_ROWS: usize = 100_000;
const MAX_CSV_COLUMNS: usize = 1024;
/// Longest single `clock.sleep` (one day): a larger value is almost always a
/// unit slip (`86400000s`), and an unbounded sleep cannot be interrupted.
const MAX_SLEEP_S: f64 = 86_400.0;

fn csv_rows(text: &str) -> Result<Value, String> {
    let mut rows = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.split(',').map(str::trim).collect::<Vec<_>>());
    let Some(header) = rows.next() else {
        return Ok(Value::list(Vec::new()));
    };
    if header.is_empty()
        || header.len() > MAX_CSV_COLUMNS
        || header.iter().any(|name| name.is_empty())
    {
        return Err(format!(
            "CSV header must contain 1..{MAX_CSV_COLUMNS} non-empty columns"
        ));
    }
    let mut output = Vec::new();
    for cells in rows {
        if output.len() == MAX_CSV_ROWS {
            return Err(format!("CSV input exceeds {MAX_CSV_ROWS} rows"));
        }
        if cells.len() > MAX_CSV_COLUMNS {
            return Err(format!("CSV row exceeds {MAX_CSV_COLUMNS} columns"));
        }
        let mut row = BTreeMap::new();
        for (index, name) in header.iter().enumerate() {
            let value = cells.get(index).copied().unwrap_or("");
            let value = value
                .parse::<i64>()
                .map(Value::Int)
                .or_else(|_| value.parse::<f64>().map(Value::Float))
                .unwrap_or_else(|_| Value::str(value.to_string()));
            row.insert((*name).to_string(), value);
        }
        output.push(Value::dict(row));
    }
    Ok(Value::list(output))
}
fn io_error_value(operation: &str, error: impl std::fmt::Display) -> Value {
    Value::err(Value::error("IoError", format!("{operation}: {error}")))
}

fn io_unit_value(operation: &str, result: std::io::Result<()>) -> Value {
    match result {
        Ok(()) => Value::ok(Value::None),
        Err(error) => io_error_value(operation, error),
    }
}

fn subprocess_error_class(error: &ChildError, proc_namespace: bool) -> &'static str {
    match (proc_namespace, error.kind) {
        (true, ChildErrorKind::Timeout) => "ProcTimeout",
        (false, ChildErrorKind::Timeout) => "CodeTimeout",
        (true, ChildErrorKind::MemoryTooLarge | ChildErrorKind::ScratchTooLarge) => {
            "ProcMemoryLimit"
        }
        (false, ChildErrorKind::MemoryTooLarge | ChildErrorKind::ScratchTooLarge) => {
            "CodeMemoryLimit"
        }
        (true, ChildErrorKind::OutputTooLarge(_)) => "ProcOutputTooLarge",
        (false, ChildErrorKind::OutputTooLarge(_)) => "CodeOutputTooLarge",
        (true, _) => "ProcError",
        (false, _) => "CodeError",
    }
}

/// The dict at argument `i`, if present (for HTTP option bags).
fn dict_at(args: &[Value], i: usize) -> Option<Rc<RefCell<DictVal>>> {
    match args.get(i) {
        Some(Value::Dict(d)) => Some(d.clone()),
        _ => None,
    }
}

/// The list at argument `i` as owned values (for db bind parameters).
fn list_at(args: &[Value], i: usize) -> Vec<Value> {
    match args.get(i) {
        Some(Value::List(l)) => l.borrow().clone(),
        _ => Vec::new(),
    }
}

/// Map a Sema value to a SQLite bind value.
fn to_sql(v: &Value) -> Result<rusqlite::types::Value, String> {
    use rusqlite::types::Value as Sv;
    crate::value::reject_typed_map_boundary(v, "SQLite bind parameter")?;
    Ok(match v {
        Value::None => Sv::Null,
        Value::Bool(b) => Sv::Integer(*b as i64),
        Value::Int(i) => Sv::Integer(*i),
        Value::BigInt(_) => return Err(
            "SQLite INTEGER is signed 64-bit; convert an arbitrary-precision int to str explicitly"
                .into(),
        ),
        Value::Rational(_) => return Err(
            "SQLite has no exact rational storage class; convert QQ to an explicit record or str"
                .into(),
        ),
        Value::Float(f) => Sv::Real(*f),
        other => Sv::Text(other.text()),
    })
}

/// Map a SQLite column value back to a Sema value.
fn from_sql(v: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef as Vr;
    match v {
        Vr::Null => Value::None,
        Vr::Integer(i) => Value::Int(i),
        Vr::Real(f) => Value::Float(f),
        Vr::Text(t) => Value::str(String::from_utf8_lossy(t).to_string()),
        Vr::Blob(b) => Value::str(String::from_utf8_lossy(b).to_string()),
    }
}

/// Run a SELECT and return each row as a dict of column→value.
fn query_rows(
    conn: &rusqlite::Connection,
    sql: &str,
    binds: &[rusqlite::types::Value],
) -> Result<Value, String> {
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
    let rows = stmt
        .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
            let mut m = BTreeMap::new();
            for (i, name) in cols.iter().enumerate() {
                m.insert(name.clone(), from_sql(row.get_ref(i)?));
            }
            Ok(Value::dict(m))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(Value::list(out))
}

#[derive(Clone, Copy)]
enum SqlToken<'a> {
    Word(&'a str),
    LeftParen,
    RightParen,
    Comma,
    Semicolon,
    Other,
}

const SQL_RESOURCE_KEYWORDS: &[&str] = &[
    "ALTER",
    "AS",
    "CREATE",
    "DELETE",
    "DROP",
    "EXISTS",
    "FROM",
    "IF",
    "IGNORE",
    "INDEX",
    "INSERT",
    "INTO",
    "JOIN",
    "LATERAL",
    "LOW_PRIORITY",
    "NOT",
    "ON",
    "ONLY",
    "OR",
    "SELECT",
    "SET",
    "TABLE",
    "UPDATE",
    "USING",
    "VALUES",
    "VIEW",
    "WHERE",
    "WITH",
];

#[derive(Debug, Default, PartialEq, Eq)]
struct SqlScopes {
    reads: Vec<String>,
    writes: Vec<String>,
}

impl SqlScopes {
    fn push_read(&mut self, scope: String) {
        if !self.reads.contains(&scope) {
            self.reads.push(scope);
        }
    }

    fn push_write(&mut self, scope: String) {
        if !self.writes.contains(&scope) {
            self.writes.push(scope);
        }
    }
}
fn authorize_sqlite_resource(
    context: rusqlite::hooks::AuthContext<'_>,
    reads: &BTreeSet<String>,
    writes: &BTreeSet<String>,
) -> rusqlite::hooks::Authorization {
    use rusqlite::hooks::{AuthAction, Authorization};

    fn contains(resources: &BTreeSet<String>, database: Option<&str>, table: &str) -> bool {
        resources.contains("*")
            || resources.contains(table)
            || database.is_some_and(|database| resources.contains(&format!("{database}.{table}")))
    }

    let schema = |table: &str| table.starts_with("sqlite_");
    let readable = |table: &str| {
        contains(reads, context.database_name, table)
            || contains(writes, context.database_name, table)
    };
    let writable = |table: &str| schema(table) || contains(writes, context.database_name, table);
    let allowed = match context.action {
        AuthAction::Read { table_name, .. } => {
            readable(table_name) || (schema(table_name) && !writes.is_empty())
        }
        AuthAction::Insert { table_name }
        | AuthAction::Delete { table_name }
        | AuthAction::Update { table_name, .. }
        | AuthAction::CreateTable { table_name }
        | AuthAction::CreateTempTable { table_name }
        | AuthAction::DropTable { table_name }
        | AuthAction::DropTempTable { table_name } => writable(table_name),
        AuthAction::CreateIndex { table_name, .. }
        | AuthAction::CreateTempIndex { table_name, .. }
        | AuthAction::DropIndex { table_name, .. }
        | AuthAction::DropTempIndex { table_name, .. }
        | AuthAction::CreateTrigger { table_name, .. }
        | AuthAction::CreateTempTrigger { table_name, .. }
        | AuthAction::DropTrigger { table_name, .. }
        | AuthAction::DropTempTrigger { table_name, .. } => writable(table_name),
        AuthAction::CreateView { view_name }
        | AuthAction::CreateTempView { view_name }
        | AuthAction::DropView { view_name }
        | AuthAction::DropTempView { view_name } => writable(view_name),
        AuthAction::AlterTable {
            database_name,
            table_name,
        } => contains(writes, Some(database_name), table_name),
        AuthAction::Analyze { table_name } => readable(table_name),
        AuthAction::Select
        | AuthAction::Transaction { .. }
        | AuthAction::Savepoint { .. }
        | AuthAction::Function { .. }
        | AuthAction::Recursive => true,
        AuthAction::Attach { .. }
        | AuthAction::Detach { .. }
        | AuthAction::Pragma { .. }
        | AuthAction::Reindex { .. }
        | AuthAction::CreateVtable { .. }
        | AuthAction::DropVtable { .. }
        | AuthAction::Unknown { .. } => false,
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

/// A deliberately small SQL lexer for policy resources. Comments, quoted
/// identifiers, non-ASCII syntax, and malformed strings return `None`; scoped
/// authority then fails closed instead of guessing what a provider or SQLite
/// will access.
fn sql_tokens(sql: &str) -> Option<Vec<SqlToken<'_>>> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte == b'\'' {
            index += 1;
            loop {
                let quoted = *bytes.get(index)?;
                index += 1;
                if quoted == b'\'' {
                    if bytes.get(index) == Some(&b'\'') {
                        index += 1;
                    } else {
                        break;
                    }
                }
            }
            tokens.push(SqlToken::Other);
            continue;
        }
        if matches!(byte, b'"' | b'`' | b'[')
            || byte == b'-' && bytes.get(index + 1) == Some(&b'-')
            || byte == b'/' && bytes.get(index + 1) == Some(&b'*')
            || !byte.is_ascii()
        {
            return None;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while bytes.get(index).is_some_and(|next| {
                next.is_ascii_alphanumeric() || matches!(*next, b'_' | b'$' | b'.')
            }) {
                index += 1;
            }
            tokens.push(SqlToken::Word(&sql[start..index]));
            continue;
        }
        tokens.push(match byte {
            b'(' => SqlToken::LeftParen,
            b')' => SqlToken::RightParen,
            b',' => SqlToken::Comma,
            b';' => SqlToken::Semicolon,
            // A separated dot could change `main . table` into a resource that
            // differs from the first token. Reject the whole derivation.
            b'.' => return None,
            _ => SqlToken::Other,
        });
        index += 1;
    }
    Some(tokens)
}

fn sql_identifier(token: SqlToken<'_>) -> Option<String> {
    let SqlToken::Word(identifier) = token else {
        return None;
    };
    if identifier.split('.').any(|segment| {
        let mut bytes = segment.bytes();
        !bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            || bytes.any(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'_' | b'$'))
            || SQL_RESOURCE_KEYWORDS
                .iter()
                .any(|keyword| segment.eq_ignore_ascii_case(keyword))
    }) {
        return None;
    }
    Some(identifier.to_string())
}

fn sql_scope_after(
    tokens: &[SqlToken<'_>],
    keyword_index: usize,
    conditional_table: bool,
) -> Option<String> {
    let mut index = keyword_index + 1;
    if conditional_table {
        for keyword in ["IF", "NOT", "EXISTS"] {
            if tokens.get(index).is_some_and(
                |token| matches!(token, SqlToken::Word(word) if word.eq_ignore_ascii_case(keyword)),
            ) {
                index += 1;
            }
        }
    }
    sql_identifier(*tokens.get(index)?)
}

/// Derive every exact table resource touched by the conservative SQL slice.
/// Ambiguous syntax returns `None`; callers feed a non-matchable sentinel to the
/// scoped checker, so unscoped code keeps SQLite breadth while scoped code must
/// use a statement whose complete resource set can be established.
fn db_sql_scopes(sql: &str) -> Option<SqlScopes> {
    let mut tokens = sql_tokens(sql)?;
    if matches!(tokens.last(), Some(SqlToken::Semicolon)) {
        tokens.pop();
    }
    if tokens
        .iter()
        .any(|token| matches!(token, SqlToken::Semicolon))
    {
        return None;
    }
    let SqlToken::Word(first) = *tokens.first()? else {
        return None;
    };
    let statement = first.to_ascii_uppercase();
    let mut scopes = SqlScopes::default();
    let mut write_from_index = None;
    match statement.as_str() {
        "SELECT" => {}
        "DELETE" => {
            let SqlToken::Word(from) = *tokens.get(1)? else {
                return None;
            };
            if !from.eq_ignore_ascii_case("FROM") {
                return None;
            }
            scopes.push_write(sql_scope_after(&tokens, 1, false)?);
            write_from_index = Some(1);
        }
        "INSERT" | "REPLACE" => {
            let into = tokens.iter().position(
                |token| matches!(token, SqlToken::Word(word) if word.eq_ignore_ascii_case("INTO")),
            )?;
            scopes.push_write(sql_scope_after(&tokens, into, false)?);
        }
        "UPDATE" => {
            scopes.push_write(sql_scope_after(&tokens, 0, false)?);
            let set = tokens.iter().position(
                |token| matches!(token, SqlToken::Word(word) if word.eq_ignore_ascii_case("SET")),
            )?;
            if tokens[1..set].iter().any(|token| {
                matches!(token, SqlToken::Comma)
                    || matches!(token, SqlToken::Word(word) if word.eq_ignore_ascii_case("JOIN"))
            }) {
                return None;
            }
        }
        "CREATE" | "DROP" => {
            let table = tokens.iter().position(
                |token| matches!(token, SqlToken::Word(word) if word.eq_ignore_ascii_case("TABLE")),
            )?;
            scopes.push_write(sql_scope_after(&tokens, table, true)?);
        }
        _ => return None,
    }
    let mut depth = 0;
    let mut source_depths = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            SqlToken::LeftParen => depth += 1,
            SqlToken::RightParen => {
                if depth == 0 {
                    return None;
                }
                source_depths.retain(|source_depth| *source_depth != depth);
                depth -= 1;
            }
            SqlToken::Comma if source_depths.contains(&depth) => return None,
            SqlToken::Word(word)
                if [
                    "WHERE",
                    "GROUP",
                    "ORDER",
                    "HAVING",
                    "LIMIT",
                    "UNION",
                    "EXCEPT",
                    "INTERSECT",
                    "RETURNING",
                    "WINDOW",
                    "SET",
                    "VALUES",
                ]
                .iter()
                .any(|clause| word.eq_ignore_ascii_case(clause)) =>
            {
                source_depths.retain(|source_depth| *source_depth != depth);
            }
            SqlToken::Word(word)
                if word.eq_ignore_ascii_case("FROM")
                    || word.eq_ignore_ascii_case("JOIN")
                    || statement == "DELETE"
                        && word.eq_ignore_ascii_case("USING")
                        && matches!(tokens.get(index + 1), Some(SqlToken::Word(_))) =>
            {
                let scope = sql_scope_after(&tokens, index, false)?;
                if matches!(tokens.get(index + 2), Some(SqlToken::LeftParen)) {
                    return None;
                }
                if write_from_index != Some(index) {
                    scopes.push_read(scope);
                }
                if (word.eq_ignore_ascii_case("FROM") || word.eq_ignore_ascii_case("USING"))
                    && !source_depths.contains(&depth)
                {
                    source_depths.push(depth);
                }
            }
            _ => {}
        }
    }
    if depth == 0 && (!scopes.reads.is_empty() || !scopes.writes.is_empty()) {
        Some(scopes)
    } else {
        None
    }
}

fn unresolved_sql_effects(sql: &str) -> (bool, bool) {
    let trimmed = sql.trim_start();
    let keyword_len = trimmed.bytes().take_while(u8::is_ascii_alphabetic).count();
    let keyword = &trimmed[..keyword_len];
    if keyword.eq_ignore_ascii_case("SELECT") {
        return (true, false);
    }
    if keyword.eq_ignore_ascii_case("DROP") || keyword.eq_ignore_ascii_case("ALTER") {
        return (false, true);
    }
    if keyword.eq_ignore_ascii_case("CREATE") {
        let creates_table = trimmed
            .split_ascii_whitespace()
            .take(4)
            .any(|word| word.eq_ignore_ascii_case("TABLE"));
        return (creates_table, true);
    }
    (true, true)
}

/// Lexically normalize a path (resolve `.` and `..` without touching the disk).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn jail_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return Err(format!("absolute path is outside the project root: {rel}"));
    }
    let root = std::fs::canonicalize(root)
        .map_err(|error| format!("cannot resolve project root {}: {error}", root.display()))?;
    let full = normalize(&root.join(rel_path));
    if !full.starts_with(&root) {
        return Err(format!("path escapes the project root: {rel}"));
    }
    let mut prefix = full.clone();
    let mut missing = Vec::new();
    loop {
        match std::fs::symlink_metadata(&prefix) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = prefix
                    .file_name()
                    .ok_or_else(|| format!("cannot resolve project path: {rel}"))?
                    .to_os_string();
                missing.push(name);
                if !prefix.pop() {
                    return Err(format!("cannot resolve project path: {rel}"));
                }
            }
            Err(error) => return Err(format!("cannot inspect project path {rel}: {error}")),
        }
    }
    let mut resolved = std::fs::canonicalize(&prefix)
        .map_err(|error| format!("cannot resolve project path {rel}: {error}"))?;
    for name in missing.into_iter().rev() {
        resolved.push(name);
    }
    let resolved = normalize(&resolved);
    if !resolved.starts_with(&root) {
        return Err(format!(
            "path escapes the project root through a symlink: {rel}"
        ));
    }
    Ok(resolved)
}

fn project_relative_scope(root: &Path, path: &Path) -> Result<String, String> {
    let root = std::fs::canonicalize(root)
        .map_err(|error| format!("cannot resolve project root {}: {error}", root.display()))?;
    let relative = path.strip_prefix(&root).map_err(|_| {
        format!(
            "resolved path is outside the project root: {}",
            path.display()
        )
    })?;
    let scope = relative
        .to_str()
        .ok_or_else(|| "resolved project path is not valid UTF-8".to_string())?
        .replace('\\', "/");
    Ok(if scope.is_empty() { ".".into() } else { scope })
}

/// Last path segment of a command / executable path (both separators).
fn cmd_basename(s: &str) -> String {
    s.rsplit(['/', '\\']).next().unwrap_or(s).to_string()
}

/// Danger-floor: writes to governance/audit state are forbidden under any posture
/// (agent-harness/sema-governance-integration.md §3A). Matches a project-relative
/// path against protected prefixes.
fn protected_write_reason(root: &Path, path: &Path) -> Option<String> {
    let root = std::fs::canonicalize(root).ok()?;
    let norm = path
        .strip_prefix(root)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    // `std.cache.memoize_disk` is the one language-level writer admitted under
    // `.sema`: it owns only this disposable data namespace. Governance,
    // journals, ledgers, packages, collectors, and database state remain
    // inaccessible through generic fs/code operations.
    let cache_path = norm == ".sema/cache" || norm.starts_with(".sema/cache/");
    for prot in [".git", ".agents", ".codex", ".claude", ".sema", "sema.toml"] {
        if prot == ".sema" && cache_path {
            continue;
        }
        let removes_protected_parent =
            norm.is_empty() || prot == norm || prot.starts_with(&format!("{norm}/"));
        if removes_protected_parent
            || norm.starts_with(&format!("{prot}/"))
            || norm.contains(&format!("/{prot}/"))
            || norm.ends_with(&format!("/{prot}"))
        {
            return Some(format!(
                "danger floor: writes under '{prot}' are forbidden (governance/audit state)"
            ));
        }
    }
    None
}

fn is_builtin_db_path(root: &Path, path: &Path) -> bool {
    let Ok(root) = std::fs::canonicalize(root) else {
        return false;
    };
    normalize(path) == root.join(".sema/db.sqlite")
}

impl Interp {
    pub(crate) fn project_path(&self, rel: &str) -> Result<PathBuf, String> {
        jail_path(&self.root, rel)
    }

    pub(crate) fn check_project_path_scope(
        &mut self,
        ctx: &Ctx,
        span: Span,
        effect: &str,
        path: &Path,
    ) -> ExecResult<()> {
        let scope = match project_relative_scope(&self.root, path) {
            Ok(scope) => scope,
            Err(error) => return self.err_at(ctx, span, "Denied", &error),
        };
        self.check_effect_op_scoped_resource(ctx, span, effect, &scope, &scope)
    }

    pub(crate) fn protected_write_reason(&self, path: &Path) -> Option<String> {
        protected_write_reason(&self.root, path)
    }

    /// Enforce the active posture's command denylist across the direct program,
    /// launcher arguments, and simple shell command words. Shell syntax that can
    /// transform or synthesize a command fails closed when a denylist is active.
    pub(crate) fn denied_command_reason(&self, program: &str, argv: &[String]) -> Option<String> {
        if self.root_denied_commands.is_empty() {
            return None;
        }
        let program_name = cmd_basename(program);
        let shell = matches!(program_name.as_str(), "sh" | "bash" | "zsh" | "dash");
        let mut candidates = vec![program_name];
        for (index, argument) in argv.iter().enumerate() {
            let shell_command =
                shell && index > 0 && argv.get(index - 1).is_some_and(|arg| arg == "-c");
            if shell_command
                && argument.bytes().any(|byte| {
                    matches!(
                        byte,
                        b'\''
                            | b'"'
                            | b'\\'
                            | b'$'
                            | b'`'
                            | b'('
                            | b')'
                            | b'{'
                            | b'}'
                            | b';'
                            | b'|'
                            | b'&'
                            | b'<'
                            | b'>'
                            | b'!'
                            | b'\n'
                            | b'\r'
                    )
                })
            {
                return Some(
                    "shell command uses syntax that cannot be reconciled with the active Cortex command denylist"
                        .to_string(),
                );
            }
            candidates.extend(argument.split_whitespace().map(cmd_basename));
        }
        for candidate in candidates {
            if self
                .root_denied_commands
                .iter()
                .any(|denied| denied == &candidate)
            {
                return Some(format!(
                    "command '{candidate}' is denied by the active Cortex posture"
                ));
            }
        }
        None
    }

    // --- path: pure path algebra (§3.6) --------------------------------------
    pub(crate) fn path_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "join" => {
                let mut p = PathBuf::new();
                for a in &args {
                    p.push(a.text());
                }
                Ok(Value::str(p.to_string_lossy().to_string()))
            }
            "basename" | "name" | "file_name" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .file_name()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "dirname" | "parent" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .parent()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "extension" | "ext" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .extension()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "stem" | "file_stem" => {
                let p = s(&args, 0);
                Ok(Value::str(
                    Path::new(&p)
                        .file_stem()
                        .map(|x| x.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ))
            }
            "with_extension" => {
                let p = s(&args, 0);
                let ext = s(&args, 1);
                Ok(Value::str(
                    Path::new(&p)
                        .with_extension(ext)
                        .to_string_lossy()
                        .to_string(),
                ))
            }
            "is_absolute" => Ok(Value::Bool(Path::new(&s(&args, 0)).is_absolute())),
            "is_relative" => Ok(Value::Bool(!Path::new(&s(&args, 0)).is_absolute())),
            "normalize" => Ok(Value::str(
                normalize(Path::new(&s(&args, 0)))
                    .to_string_lossy()
                    .to_string(),
            )),
            "components" | "split" => {
                let p = s(&args, 0);
                let parts: Vec<Value> = Path::new(&p)
                    .components()
                    .map(|c| Value::str(c.as_os_str().to_string_lossy().to_string()))
                    .collect();
                Ok(Value::list(parts))
            }
            "exists" => {
                let rel = s(&args, 0);
                let full = match self.project_path(&rel) {
                    Ok(path) => path,
                    Err(e) => return self.err_at(ctx, span, "Denied", &e),
                };
                self.check_project_path_scope(ctx, span, "fs.read", &full)?;
                Ok(Value::Bool(full.exists()))
            }
            // Lexical, component-aware confinement checks; `runs_evil` is not
            // below `runs`, and parent traversal is always rejected.
            "is_relative_to" => {
                let path_text = s(&args, 0);
                let base_text = s(&args, 1);
                let path = Path::new(&path_text);
                let base = Path::new(&base_text);
                Ok(Value::Bool(
                    path.starts_with(base)
                        && !path
                            .components()
                            .any(|component| matches!(component, Component::ParentDir)),
                ))
            }
            "contains_parent_ref" => {
                Ok(Value::Bool(Path::new(&s(&args, 0)).components().any(
                    |component| matches!(component, Component::ParentDir),
                )))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'path.{op}'"),
            ),
        }
    }

    // --- fs: real filesystem, rooted at the project (§3.6) -------------------
    pub(crate) fn fs_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal.record("effect", &[("op", format!("fs.{op}"))]);
        let rel = s(&args, 0);
        let full = match self.project_path(&rel) {
            Ok(path) => path,
            Err(e) => return self.err_at(ctx, span, "Denied", &e),
        };
        let destination = if matches!(op, "copy" | "move" | "rename") {
            let rel = s(&args, 1);
            let path = match self.project_path(&rel) {
                Ok(path) => path,
                Err(error) => return self.err_at(ctx, span, "Denied", &error),
            };
            Some((rel, path))
        } else {
            None
        };
        match op {
            "read" | "read_text" | "read_bytes" | "read_json" | "read_csv" | "list" | "exists"
            | "is_dir" | "is_file" => {
                self.check_project_path_scope(ctx, span, "fs.read", &full)?;
            }
            "write" | "write_text" | "write_bytes" | "append" | "remove" | "delete" | "mkdir"
            | "touch" => {
                self.check_project_path_scope(ctx, span, "fs.write", &full)?;
            }
            "copy" => {
                self.check_project_path_scope(ctx, span, "fs.read", &full)?;
                self.check_project_path_scope(
                    ctx,
                    span,
                    "fs.write",
                    &destination.as_ref().unwrap().1,
                )?;
            }
            "move" | "rename" => {
                self.check_project_path_scope(ctx, span, "fs.write", &full)?;
                self.check_project_path_scope(
                    ctx,
                    span,
                    "fs.write",
                    &destination.as_ref().unwrap().1,
                )?;
            }
            _ => {}
        }
        let protected_paths = match op {
            "write" | "write_text" | "write_bytes" | "append" | "remove" | "delete" | "mkdir"
            | "touch" => vec![&full],
            "copy" => vec![&destination.as_ref().unwrap().1],
            "move" | "rename" => vec![&full, &destination.as_ref().unwrap().1],
            _ => Vec::new(),
        };
        for path in protected_paths {
            if let Some(reason) = protected_write_reason(&self.root, path) {
                return self.err_at(ctx, span, "Denied", &reason);
            }
        }
        match op {
            "read" | "read_text" => {
                let result =
                    crate::confined_fs::read(&self.root, Path::new(&rel)).and_then(|bytes| {
                        String::from_utf8(bytes).map_err(|error| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, error)
                        })
                    });
                Ok(match result {
                    Ok(text) => Value::str(text),
                    Err(error) => io_error_value(&format!("fs.read {rel}"), error),
                })
            }
            "read_bytes" => Ok(
                match crate::confined_fs::read(&self.root, Path::new(&rel)) {
                    Ok(bytes) => Value::Bytes(Rc::new(bytes)),
                    Err(error) => io_error_value(&format!("fs.read_bytes {rel}"), error),
                },
            ),
            "read_json" => {
                let result = crate::confined_fs::read(&self.root, Path::new(&rel))
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string()));
                Ok(match result {
                    Ok(text) => match crate::json::parse(&text) {
                        Ok(value) => value,
                        Err(error) => Value::err(Value::error(
                            "JsonError",
                            format!("fs.read_json {rel}: {error}"),
                        )),
                    },
                    Err(error) => io_error_value(&format!("fs.read_json {rel}"), error),
                })
            }
            "read_csv" => {
                let result = crate::confined_fs::read(&self.root, Path::new(&rel))
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string()))
                    .and_then(|text| csv_rows(&text));
                Ok(match result {
                    Ok(value) => value,
                    Err(error) => Value::err(Value::error(
                        "CsvError",
                        format!("fs.read_csv {rel}: {error}"),
                    )),
                })
            }
            "write" | "write_text" => {
                let content = s(&args, 1);
                Ok(io_unit_value(
                    &format!("fs.write {rel}"),
                    crate::confined_fs::write(&self.root, Path::new(&rel), content.as_bytes()),
                ))
            }
            "write_bytes" => {
                let Some(value) = args.get(1) else {
                    return self.err_at(
                        ctx,
                        span,
                        "ShapeError",
                        "fs.write_bytes requires a path and byte value",
                    );
                };
                let bytes = match crate::byteseq::from_value(value, "fs.write_bytes data") {
                    Ok(bytes) => bytes,
                    Err((kind, message)) => return self.err_at(ctx, span, kind, &message),
                };
                Ok(io_unit_value(
                    &format!("fs.write_bytes {rel}"),
                    crate::confined_fs::write(&self.root, Path::new(&rel), &bytes),
                ))
            }
            "append" => {
                let content = s(&args, 1);
                Ok(io_unit_value(
                    &format!("fs.append {rel}"),
                    crate::confined_fs::append(&self.root, Path::new(&rel), content.as_bytes()),
                ))
            }
            "touch" => Ok(io_unit_value(
                &format!("fs.touch {rel}"),
                crate::confined_fs::touch(&self.root, Path::new(&rel)),
            )),
            "exists" | "is_dir" | "is_file" => {
                let result = crate::confined_fs::entry_kind(&self.root, Path::new(&rel));
                Ok(match result {
                    Ok(kind) => Value::Bool(match op {
                        "exists" => kind.is_some(),
                        "is_dir" => kind == Some(crate::confined_fs::EntryKind::Directory),
                        "is_file" => kind == Some(crate::confined_fs::EntryKind::File),
                        _ => unreachable!(),
                    }),
                    Err(error) => io_error_value(&format!("fs.{op} {rel}"), error),
                })
            }
            "list" => Ok(
                match crate::confined_fs::list(&self.root, Path::new(&rel)) {
                    Ok(names) => Value::list(
                        names
                            .into_iter()
                            .map(|name| Value::str(name.to_string_lossy().into_owned()))
                            .collect(),
                    ),
                    Err(error) => io_error_value(&format!("fs.list {rel}"), error),
                },
            ),
            "remove" | "delete" => Ok(io_unit_value(
                &format!("fs.remove {rel}"),
                crate::confined_fs::remove(&self.root, Path::new(&rel)),
            )),
            "mkdir" => Ok(io_unit_value(
                &format!("fs.mkdir {rel}"),
                crate::confined_fs::create_dir_all(&self.root, Path::new(&rel)),
            )),
            "copy" => {
                let (destination_rel, _) = destination.as_ref().unwrap();
                Ok(io_unit_value(
                    &format!("fs.copy {rel} -> {destination_rel}"),
                    crate::confined_fs::copy(
                        &self.root,
                        Path::new(&rel),
                        Path::new(destination_rel),
                    ),
                ))
            }
            "move" | "rename" => {
                let (destination_rel, _) = destination.as_ref().unwrap();
                Ok(io_unit_value(
                    &format!("fs.move {rel} -> {destination_rel}"),
                    crate::confined_fs::rename(
                        &self.root,
                        Path::new(&rel),
                        Path::new(destination_rel),
                    ),
                ))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'fs.{op}'"),
            ),
        }
    }

    // --- env: real process environment (§3.6) --------------------------------
    pub(crate) fn env_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("env.{op}"))]);
        match op {
            "var" | "get" | "read" => {
                let key = s(&args, 0);
                Ok(std::env::var(&key).map(Value::str).unwrap_or(Value::None))
            }
            "has" => Ok(Value::Bool(std::env::var(s(&args, 0)).is_ok())),
            "set" => {
                std::env::set_var(s(&args, 0), s(&args, 1));
                Ok(Value::None)
            }
            "unset" => {
                std::env::remove_var(s(&args, 0));
                Ok(Value::None)
            }
            "all" => Ok(dict(
                std::env::vars()
                    .map(|(k, v)| (k, v))
                    .collect::<Vec<_>>()
                    .iter()
                    .map(|(k, v)| (k.as_str(), Value::str(v.clone())))
                    .collect(),
            )),
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'env.{op}'"),
            ),
        }
    }

    // --- memory: real in-process key/value store (§3.6) ----------------------
    pub(crate) fn memory_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "set" | "put" | "store" | "retain" => {
                let key = s(&args, 0);
                let val = args.get(1).cloned().unwrap_or(Value::None);
                self.memory.insert(key, val);
                Ok(Value::None)
            }
            "get" | "recall" | "query" => Ok(self
                .memory
                .get(&s(&args, 0))
                .cloned()
                .unwrap_or(Value::None)),
            "has" => Ok(Value::Bool(self.memory.contains_key(&s(&args, 0)))),
            "delete" | "remove" | "forget" => {
                self.memory.remove(&s(&args, 0));
                Ok(Value::None)
            }
            "keys" | "list" => Ok(Value::list(
                self.memory.keys().map(|k| Value::str(k.clone())).collect(),
            )),
            "clear" => {
                self.memory.clear();
                Ok(Value::None)
            }
            "search" => {
                let needle = s(&args, 0).to_lowercase();
                let hits: Vec<Value> = self
                    .memory
                    .iter()
                    .filter(|(k, v)| {
                        k.to_lowercase().contains(&needle)
                            || v.text().to_lowercase().contains(&needle)
                    })
                    .map(|(k, _)| Value::str(k.clone()))
                    .collect();
                Ok(Value::list(hits))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'memory.{op}'"),
            ),
        }
    }

    // --- proc: real subprocess execution, policy-gated at fn entry (§3.6) -----
    pub(crate) fn proc_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("proc.{op}"))]);
        let (program, argv): (String, Vec<String>) = match op {
            "run" | "spawn" | "exec" => {
                let prog = s(&args, 0);
                let argv = match args.get(1) {
                    Some(Value::List(l)) => l.borrow().iter().map(Value::text).collect(),
                    Some(other) => vec![other.text()],
                    None => Vec::new(),
                };
                (prog, argv)
            }
            "shell" => ("/bin/sh".to_string(), vec!["-c".to_string(), s(&args, 0)]),
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation 'proc.{op}'"),
                )
            }
        };
        self.check_effect_op_scoped_resource(ctx, span, "proc.run", &program, &program)?;
        if let Some(reason) = self.denied_command_reason(&program, &argv) {
            return self.err_at(ctx, span, "Denied", &reason);
        }
        let prepared = match self.sandbox_command(program, argv) {
            Ok(command) => command,
            Err(reason) => return self.err_at(ctx, span, "Denied", &reason),
        };
        let mut command = std::process::Command::new(&prepared.program);
        command.args(&prepared.argv).current_dir(&self.root);
        let result = match prepared.scratch.as_deref() {
            Some(scratch) => run_bounded_sandboxed(
                &mut command,
                &format!("proc.{op} '{}'", prepared.program),
                DEFAULT_COMMAND_LIMITS,
                None,
                Some(scratch),
            ),
            None => run_bounded(
                &mut command,
                &format!("proc.{op} '{}'", prepared.program),
                DEFAULT_COMMAND_LIMITS,
            ),
        };
        self.release_sandbox_scratch(prepared.scratch.as_deref());
        match result {
            Ok(out) => Ok(dict(vec![
                (
                    "stdout",
                    Value::str(String::from_utf8_lossy(&out.stdout).to_string()),
                ),
                (
                    "stderr",
                    Value::str(String::from_utf8_lossy(&out.stderr).to_string()),
                ),
                ("code", Value::Int(out.status.code().unwrap_or(-1) as i64)),
            ])),
            Err(error) => self.err_at(
                ctx,
                span,
                subprocess_error_class(&error, true),
                &format!("proc.{op} '{}': {error}", prepared.program),
            ),
        }
    }

    // --- net: real HTTP(S) via ureq, with full request control (§3.6) --------
    // Simple forms return the response body; `request`/`fetch` return the full
    // `{status, headers, body}`. Every form accepts an options dict exposing all
    // the HTTP knobs: `headers`, `bearer`/`auth`, `query`, `timeout_ms`, `body`.
    pub(crate) fn net_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("net.{op}"))]);
        match op {
            "connect" => {
                let target = s(&args, 0);
                self.check_endpoint(ctx, &target, span)?;
                let addr = target
                    .strip_prefix("https://")
                    .or_else(|| target.strip_prefix("http://"))
                    .unwrap_or(&target);
                let hostport = addr.split('/').next().unwrap_or(addr);
                let hostport = if hostport.contains(':') {
                    hostport.to_string()
                } else {
                    format!("{hostport}:80")
                };
                use std::net::ToSocketAddrs;
                let ok = hostport
                    .to_socket_addrs()
                    .ok()
                    .and_then(|mut it| it.next())
                    .map(|sa| {
                        std::net::TcpStream::connect_timeout(&sa, std::time::Duration::from_secs(5))
                            .is_ok()
                    })
                    .unwrap_or(false);
                Ok(Value::Bool(ok))
            }
            "get" | "delete" | "head" => {
                let url = s(&args, 0);
                self.check_endpoint(ctx, &url, span)?;
                self.http(
                    ctx,
                    &op.to_uppercase(),
                    &url,
                    None,
                    dict_at(&args, 1),
                    false,
                    span,
                )
            }
            "post" | "put" | "patch" => {
                let url = s(&args, 0);
                self.check_endpoint(ctx, &url, span)?;
                if let Some(value) = args.get(1) {
                    if let Err(reason) =
                        crate::value::reject_typed_map_boundary(value, "HTTP request")
                    {
                        return self.err_at(ctx, span, "NetTypeError", &reason);
                    }
                    if let Err(reason) =
                        crate::value::reject_rational_boundary(value, "HTTP request")
                    {
                        return self.err_at(ctx, span, "NetTypeError", &reason);
                    }
                }
                self.http(
                    ctx,
                    &op.to_uppercase(),
                    &url,
                    Some(s(&args, 1)),
                    dict_at(&args, 2),
                    false,
                    span,
                )
            }
            // Full control + full response. `request({url, method, ...})` or
            // `fetch(url, {...})`.
            "request" | "fetch" => {
                let (url, opts) = if op == "request" {
                    let opts = dict_at(&args, 0);
                    let url = opts
                        .as_ref()
                        .and_then(|o| o.borrow().get("url").map(Value::text))
                        .unwrap_or_default();
                    (url, opts)
                } else {
                    (s(&args, 0), dict_at(&args, 1))
                };
                let method = opts
                    .as_ref()
                    .and_then(|o| o.borrow().get("method").map(|v| v.text().to_uppercase()))
                    .unwrap_or_else(|| "GET".to_string());
                self.check_endpoint(ctx, &url, span)?;
                self.http(ctx, &method, &url, None, opts, true, span)
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'net.{op}'"),
            ),
        }
    }

    /// Real HTTP(S) via ureq (rustls-backed — `https://` needs no system TLS).
    /// `opts` exposes every knob: `headers` (dict), `bearer` (token) / `auth`
    /// (raw Authorization), `query` (dict), `timeout_ms`, and `body`. When `full`,
    /// returns `{status, headers, body}`; otherwise just the body string. A 4xx/
    /// 5xx still returns its body; a transport failure raises `NetError`.
    fn http(
        &mut self,
        ctx: &Ctx,
        method: &str,
        url: &str,
        mut body: Option<String>,
        opts: Option<Rc<RefCell<DictVal>>>,
        full: bool,
        span: Span,
    ) -> ExecResult<Value> {
        if let Some(options) = &opts {
            let options = Value::Dict(options.clone());
            if let Err(reason) = crate::value::reject_typed_map_boundary(&options, "HTTP request") {
                return self.err_at(ctx, span, "NetTypeError", &reason);
            }
            if let Err(reason) = crate::value::reject_rational_boundary(&options, "HTTP request") {
                return self.err_at(ctx, span, "NetTypeError", &reason);
            }
        }
        // Connection-level knobs are read once;
        // per-request headers/query are re-applied on each attempt below.
        let (retries, backoff_ms, redirects) = match &opts {
            Some(o) => {
                let o = o.borrow();
                let num = |k: &str| o.get(k).and_then(|v| v.as_f64());
                (
                    num("retries").unwrap_or(0.0) as u32,
                    num("retry_backoff_ms").unwrap_or(0.0) as u64,
                    num("redirects"),
                )
            }
            None => (0, 0, None),
        };
        if redirects.is_some_and(|count| count != 0.0) {
            return self.err_at(
                ctx,
                span,
                "RedirectPolicyError",
                "automatic redirects are disabled until every hop is re-authorized; use redirects=0",
            );
        }
        if body.is_none() {
            if let Some(o) = &opts {
                body = o.borrow().get("body").map(Value::text);
            }
        }
        // Never let a 3xx response reach a destination that check_endpoint did
        // not authorize. Per-hop validation can later replace this hard zero.
        let agent = ureq::builder().redirects(0).build();
        let mut attempt = 0u32;
        let r = loop {
            let mut req = agent
                .request(method, url)
                .set("Content-Type", "application/json");
            if let Some(o) = &opts {
                let o = o.borrow();
                if let Some(Value::Dict(h)) = o.get("headers") {
                    let header_map = h.borrow();
                    let headers = match header_map.string_entries() {
                        Ok(headers) => headers,
                        Err(_) => {
                            return self.err_at(
                                ctx,
                                span,
                                "NetTypeError",
                                "HTTP headers require string dictionary keys",
                            )
                        }
                    };
                    for (k, v) in headers {
                        req = req.set(k, &v.text());
                    }
                }
                if let Some(b) = o.get("bearer") {
                    req = req.set("Authorization", &format!("Bearer {}", b.text()));
                }
                if let Some(a) = o.get("auth") {
                    req = req.set("Authorization", &a.text());
                }
                if let Some(Value::Dict(q)) = o.get("query") {
                    let query_map = q.borrow();
                    let query = match query_map.string_entries() {
                        Ok(query) => query,
                        Err(_) => {
                            return self.err_at(
                                ctx,
                                span,
                                "NetTypeError",
                                "HTTP query parameters require string dictionary keys",
                            )
                        }
                    };
                    for (k, v) in query {
                        req = req.query(k, &v.text());
                    }
                }
                if let Some(ms) = o.get("timeout_ms").and_then(|v| v.as_f64()) {
                    req = req.timeout(std::time::Duration::from_millis(ms as u64));
                }
            }
            let resp = match &body {
                Some(b) => req.send_string(b),
                None => req.call(),
            };
            match resp {
                Ok(r) => break r,
                // An HTTP error status carries a body — return it, do not retry.
                Err(ureq::Error::Status(_code, r)) => break r,
                // A transport failure is retried up to `retries` times (backoff scales
                // linearly with the attempt), then surfaced.
                Err(e) => {
                    if attempt < retries {
                        attempt += 1;
                        if backoff_ms > 0 {
                            std::thread::sleep(std::time::Duration::from_millis(
                                backoff_ms * attempt as u64,
                            ));
                        }
                        continue;
                    }
                    return self.err_at(
                        ctx,
                        span,
                        "NetError",
                        &format!("{method} {url} (after {} attempt(s)): {e}", attempt + 1),
                    );
                }
            }
        };
        if !full {
            return Ok(Value::str(r.into_string().unwrap_or_default()));
        }
        let status = r.status() as i64;
        let mut headers = BTreeMap::new();
        for name in r.headers_names() {
            if let Some(v) = r.header(&name) {
                headers.insert(name.clone(), Value::str(v.to_string()));
            }
        }
        let body_str = r.into_string().unwrap_or_default();
        Ok(dict(vec![
            ("status", Value::Int(status)),
            ("headers", Value::dict(headers)),
            ("body", Value::str(body_str)),
        ]))
    }

    // --- code: execution + patching (policy-gated at fn entry; §3.6) ----------
    pub(crate) fn code_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal
            .record("effect", &[("op", format!("code.{op}"))]);
        match op {
            // Execute a shell command line (the `code.exec` capability).
            "exec" => {
                let cmdline = s(&args, 0);
                let shell = "/bin/sh";
                self.check_effect_op_scoped_resource(ctx, span, "code.exec", &cmdline, &cmdline)?;
                if let Some(reason) =
                    self.denied_command_reason(shell, &["-c".to_string(), cmdline.clone()])
                {
                    return self.err_at(ctx, span, "Denied", &reason);
                }
                let prepared = match self
                    .sandbox_command(shell.to_string(), vec!["-c".to_string(), cmdline.clone()])
                {
                    Ok(command) => command,
                    Err(reason) => return self.err_at(ctx, span, "Denied", &reason),
                };
                let mut command = std::process::Command::new(&prepared.program);
                command.args(&prepared.argv).current_dir(&self.root);
                let result = match prepared.scratch.as_deref() {
                    Some(scratch) => run_bounded_sandboxed(
                        &mut command,
                        "code.exec",
                        DEFAULT_COMMAND_LIMITS,
                        None,
                        Some(scratch),
                    ),
                    None => run_bounded(&mut command, "code.exec", DEFAULT_COMMAND_LIMITS),
                };
                self.release_sandbox_scratch(prepared.scratch.as_deref());
                match result {
                    Ok(out) => Ok(dict(vec![
                        (
                            "stdout",
                            Value::str(String::from_utf8_lossy(&out.stdout).to_string()),
                        ),
                        (
                            "stderr",
                            Value::str(String::from_utf8_lossy(&out.stderr).to_string()),
                        ),
                        ("code", Value::Int(out.status.code().unwrap_or(-1) as i64)),
                    ])),
                    Err(error) => self.err_at(
                        ctx,
                        span,
                        subprocess_error_class(&error, false),
                        &format!("code.exec: {error}"),
                    ),
                }
            }
            // Patch a file by literal find/replace: `code.patch(path, find, replace)`.
            "patch" => {
                let rel = s(&args, 0);
                let find = s(&args, 1);
                let replace = s(&args, 2);
                let full = match self.project_path(&rel) {
                    Ok(path) => path,
                    Err(error) => return self.err_at(ctx, span, "Denied", &error),
                };
                self.check_project_path_scope(ctx, span, "code.patch", &full)?;
                if let Some(reason) = protected_write_reason(&self.root, &full) {
                    return self.err_at(ctx, span, "Denied", &reason);
                }
                let bytes = match crate::confined_fs::read(&self.root, Path::new(&rel)) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        return self.err_at(
                            ctx,
                            span,
                            "IoError",
                            &format!("code.patch read {rel}: {error}"),
                        );
                    }
                };
                let text = match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(error) => {
                        return self.err_at(
                            ctx,
                            span,
                            "DTypeError",
                            &format!("code.patch source is not UTF-8: {error}"),
                        );
                    }
                };
                if find.is_empty() {
                    return self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "code.patch find text must not be empty",
                    );
                }
                let count = text.matches(&find).count();
                let patched = text.replace(&find, &replace);
                if let Err(error) =
                    crate::confined_fs::write(&self.root, Path::new(&rel), patched.as_bytes())
                {
                    return self.err_at(
                        ctx,
                        span,
                        "IoError",
                        &format!("code.patch write {rel}: {error}"),
                    );
                }
                let count = i64::try_from(count).map_err(|_| {
                    crate::errors::Flow::Error(crate::errors::RtError::new(
                        "ResourceLimit",
                        format!(
                            "code.patch replacement count exceeds i64 [{}]",
                            self.locate(&ctx.module, span)
                        ),
                    ))
                })?;
                Ok(Value::Int(count))
            }
            // Model-backed code generation routes through the generate seam (§5.43).
            "gen" => {
                let prompt = s(&args, 0);
                crate::prelude::authorize_configured_model(
                    self, ctx, span, "generate", "generate",
                )?;
                self.agent_generate_observed(ctx, span, &prompt, 512, || {
                    format!("// [deterministic] {prompt}")
                })
                .map(Value::str)
            }
            // LIVE hot-patch of the running program (§5.11 frontier): reparse
            // `source` and swap the named functions/methods in the running
            // interpreter, so the next call executes the rewritten code. Gated by
            // the live-patch switch — denied (and journaled) when off.
            "hotpatch" | "reload" => {
                let source = s(&args, 0);
                if !self.live_patch_enabled() {
                    self.journal.decision(
                        "hotpatch",
                        &[
                            ("verdict", "denied".to_string()),
                            (
                                "reason",
                                "live patching disabled ([heal] apply != \"live\")".to_string(),
                            ),
                        ],
                    );
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        "runtime hot-patching is disabled; set [heal] apply = \"live\" (or SEMA_HEAL_LIVE=1) to allow live code changes",
                    );
                }
                let module = ctx.module.clone();
                match self.apply_live_patch(&module, &source, "code.hotpatch") {
                    Ok(n) => {
                        let mode = self.heal_mode().label();
                        self.journal.modification(
                            "code.hotpatch",
                            &[
                                ("module", module),
                                ("functions", n.to_string()),
                                ("status", "applied".to_string()),
                                ("mode", mode.to_string()),
                            ],
                        );
                        Ok(Value::Int(n))
                    }
                    Err(e) => self.err_at(ctx, span, "CodeError", &format!("code.hotpatch: {e}")),
                }
            }
            // Durably revert the persistent patch overlay (§5.11): the next load
            // runs the base source. Returns the number of patches deactivated.
            "revert" => {
                if let Err(error) = self.journal.run_id() {
                    return self.err_at(ctx, span, "CodeError", &format!("code.revert: {error}"));
                }
                if !self.live_patch_enabled() {
                    return self.err_at(
                        ctx,
                        span,
                        "Denied",
                        "live patching is disabled; nothing to revert",
                    );
                }
                match self.revert_patches() {
                    Ok(reverted) => Ok(Value::Int(reverted)),
                    Err(error) => {
                        self.err_at(ctx, span, "CodeError", &format!("code.revert: {error}"))
                    }
                }
            }
            // The active durable patch ids (`code.patches()` — inspection).
            "patches" => match self.active_patches() {
                Ok(patches) => Ok(Value::list(
                    patches
                        .into_iter()
                        .map(|patch| Value::str(patch.id))
                        .collect(),
                )),
                Err(error) => {
                    self.err_at(ctx, span, "CodeError", &format!("code.patches: {error}"))
                }
            },
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'code.{op}'"),
            ),
        }
    }

    // --- clock: deterministic `now` + real wall time (§3.6) ------------------
    pub(crate) fn clock_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: &[Value],
        span: Span,
    ) -> ExecResult<Value> {
        let real_ms = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0)
        };
        match op {
            // Deterministic clock (hermetic runs + VM/interpreter parity): a fixed
            // epoch, like a seeded RNG. Real wall time is `wall_*`/`mono_ms`.
            "now" | "now_epoch_s" | "epoch_s" | "epoch" => {
                Ok(Value::Int(crate::interp::FIXED_EPOCH))
            }
            "now_ms" | "epoch_ms" => Ok(Value::Int(crate::interp::FIXED_EPOCH * 1000)),
            // Real wall clock.
            "wall_s" | "wall_now" => Ok(Value::Int((real_ms() / 1000.0) as i64)),
            "wall_ms" | "mono_ms" => Ok(Value::Float(real_ms())),
            // `clock.sleep(duration)`: block for a time Quantity (`50ms`) of wall
            // time — the way to wait without polling the clock. One
            // `clock.sleep` effect per call, however long it blocks.
            "sleep" => {
                let [duration] = args else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "clock.sleep expects one duration, got {} arguments",
                            args.len()
                        ),
                    );
                };
                let Some(q) = crate::domains::as_quantity_val(duration) else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "clock.sleep expects a time quantity such as 50ms, got {}",
                            duration.type_name()
                        ),
                    );
                };
                if q.dimensions() != sema_core::units::TIME {
                    return self.err_at(
                        ctx,
                        span,
                        "DimensionError",
                        &format!(
                            "clock.sleep expects a time quantity, got {}",
                            duration.display()
                        ),
                    );
                }
                let seconds = q.value_si();
                if !(seconds.is_finite() && (0.0..=MAX_SLEEP_S).contains(&seconds)) {
                    return self.err_at(
                        ctx,
                        span,
                        "ValueError",
                        &format!(
                            "clock.sleep duration must be between 0 s and {MAX_SLEEP_S} s, got {}",
                            duration.display()
                        ),
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                Ok(Value::None)
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'clock.{op}'"),
            ),
        }
    }

    // --- db: pluggable SQL backend, embedded SQLite by default (§3.6) --------
    // A `@provides("db")` Sema function replaces the backend entirely (Postgres,
    // MySQL, a REST DB — anything reachable from Sema); `[db] path` points the
    // built-in SQLite at a different file. Otherwise an embedded SQLite database
    // at `<root>/.sema/db.sqlite`.
    pub(crate) fn db_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        self.journal.record("effect", &[("op", format!("db.{op}"))]);
        // Normalize every operation to `(sql, params)` so both the built-in and a
        // user backend see one uniform shape.
        let (sql, params): (String, Vec<Value>) = match op {
            "exec" | "write" | "run" | "query" | "read" | "select" => {
                (s(&args, 0), list_at(&args, 1))
            }
            "count" => (format!("SELECT COUNT(*) FROM {}", s(&args, 0)), Vec::new()),
            "clear" => (format!("DELETE FROM {}", s(&args, 0)), Vec::new()),
            "drop" => (format!("DROP TABLE IF EXISTS {}", s(&args, 0)), Vec::new()),
            "insert" => match args.get(1) {
                Some(Value::Dict(d)) => {
                    let d = d.borrow();
                    let entries = match d.string_entries() {
                        Ok(entries) => entries,
                        Err(_) => {
                            return self.err_at(
                                ctx,
                                span,
                                "DbError",
                                "db.insert row requires string column keys",
                            )
                        }
                    };
                    let cols: Vec<String> = entries
                        .iter()
                        .map(|(column, _)| (*column).to_string())
                        .collect();
                    let placeholders = vec!["?"; cols.len()].join(", ");
                    let sql = format!(
                        "INSERT INTO {} ({}) VALUES ({})",
                        s(&args, 0),
                        cols.join(", "),
                        placeholders
                    );
                    (
                        sql,
                        entries
                            .into_iter()
                            .map(|(_, value)| value.clone())
                            .collect(),
                    )
                }
                _ => {
                    return self.err_at(
                        ctx,
                        span,
                        "DbError",
                        "db.insert(table, row): row must be a dict of column=value",
                    )
                }
            },
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation 'db.{op}'"),
                )
            }
        };

        let convenience = matches!(op, "count" | "clear" | "drop" | "insert");
        let scopes = if convenience {
            sql_identifier(SqlToken::Word(&s(&args, 0))).map(|scope| {
                let mut scopes = SqlScopes::default();
                if op == "count" {
                    scopes.push_read(scope);
                } else {
                    scopes.push_write(scope);
                }
                scopes
            })
        } else {
            db_sql_scopes(&sql)
        };
        if let Some(scopes) = &scopes {
            for (effect, resources) in [
                ("db.read", scopes.reads.as_slice()),
                ("db.write", scopes.writes.as_slice()),
            ] {
                for scope in resources {
                    self.check_effect_op_scoped_resource(
                        ctx,
                        span,
                        effect,
                        scope,
                        &format!("table:{scope}"),
                    )?;
                }
            }
        } else {
            let (reads, writes) = if convenience {
                (op == "count", op != "count")
            } else {
                unresolved_sql_effects(&sql)
            };
            for (effect, required) in [("db.read", reads), ("db.write", writes)] {
                if required {
                    self.check_effect_op_scoped_resource(
                        ctx,
                        span,
                        effect,
                        crate::calls::UNRESOLVED_EFFECT_SCOPE,
                        "ambiguous SQL resource",
                    )?;
                }
            }
        }

        let provider_is_registered =
            self.capability_providers.contains_key("db") && !self.active_providers.contains("db");
        if provider_is_registered {
            let (reads, writes) = match &scopes {
                Some(scopes) => (!scopes.reads.is_empty(), !scopes.writes.is_empty()),
                None if convenience => (op == "count", op != "count"),
                None => unresolved_sql_effects(&sql),
            };
            let constrained = reads && self.effect_op_is_resource_constrained("db.read")
                || writes && self.effect_op_is_resource_constrained("db.write");
            if constrained {
                return self.err_at(
                    ctx,
                    span,
                    "Denied",
                    "external database providers cannot enforce scoped table authority; use embedded SQLite or an unscoped db.read/db.write grant",
                );
            }
        }

        // A registered backend (§5.52) handles it: `def backend(op, sql, params)`.
        match self.dispatch_provider(
            "db",
            vec![
                Value::str(op),
                Value::str(sql.clone()),
                Value::list(params.clone()),
            ],
        ) {
            Ok(Some(result)) => return Ok(result),
            Ok(None) => {}
            Err(error) => return self.err_at(ctx, span, "DbProviderError", &error),
        }

        // Built-in embedded SQLite.
        if let Err(e) = self.ensure_db() {
            return self.err_at(ctx, span, "DbError", &format!("open db: {e}"));
        }
        let binds = match params.iter().map(to_sql).collect::<Result<Vec<_>, _>>() {
            Ok(binds) => binds,
            Err(error) => return self.err_at(ctx, span, "DbError", &error),
        };
        // rusqlite 0.43: installing or clearing the authorizer needs the connection mutably.
        let conn = self.db_conn.as_mut().unwrap();
        let (reads, writes) = match &scopes {
            Some(scopes) => (
                scopes.reads.iter().cloned().collect::<BTreeSet<_>>(),
                scopes.writes.iter().cloned().collect::<BTreeSet<_>>(),
            ),
            None => {
                let (read, write) = unresolved_sql_effects(&sql);
                let reads = read
                    .then(|| BTreeSet::from(["*".to_string()]))
                    .unwrap_or_default();
                let writes = write
                    .then(|| BTreeSet::from(["*".to_string()]))
                    .unwrap_or_default();
                (reads, writes)
            }
        };
        // A scoped statement must never run without its authorizer.
        if let Err(e) = conn.authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
            authorize_sqlite_resource(context, &reads, &writes)
        })) {
            return self.err_at(
                ctx,
                span,
                "DbError",
                &format!("install sqlite authorizer: {e}"),
            );
        }
        let out: Result<Value, String> = match op {
            "query" | "read" | "select" => query_rows(conn, &sql, &binds),
            "count" => conn
                .query_row(&sql, [], |r| r.get::<_, i64>(0))
                .map(Value::Int)
                .map_err(|e| e.to_string()),
            "drop" => conn
                .execute(&sql, [])
                .map(|_| Value::None)
                .map_err(|e| e.to_string()),
            _ => conn
                .execute(&sql, rusqlite::params_from_iter(binds.iter()))
                .map(|n| Value::Int(n as i64))
                .map_err(|e| e.to_string()),
        };
        // A scope left installed would govern the next statement, so a failed clear is an error.
        if scopes.is_some() {
            if let Err(e) = conn.authorizer(
                None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>,
            ) {
                return self.err_at(
                    ctx,
                    span,
                    "DbError",
                    &format!("clear sqlite authorizer: {e}"),
                );
            }
        }
        out.or_else(|e| self.err_at(ctx, span, "DbError", &e))
    }

    /// Open the built-in SQLite database lazily. Location precedence: `[db] url`
    /// (a `sqlite://…`/`:memory:`/path DSN), then `[db] path`, then the default
    /// `<root>/.sema/db.sqlite`. A non-SQLite server DSN (`postgres://…`) is not
    /// the built-in engine — it needs a `@provides("db")` backend, so this errors
    /// with a pointer rather than silently doing the wrong thing.
    fn ensure_db(&mut self) -> Result<(), String> {
        if self.db_conn.is_some() {
            return Ok(());
        }
        // Resolve a SQLite target (`:memory:` or a file path) from the DSN/config.
        let target: String = if let Some(url) = self.config.values.get("db.url") {
            let u = url.trim();
            if let Some(rest) = u.strip_prefix("sqlite://") {
                rest.to_string()
            } else if u == ":memory:" {
                ":memory:".to_string()
            } else if u.contains("://") {
                return Err(format!(
                    "db url '{u}' requires a @provides(\"db\") backend (LANGUAGE §3.6); the built-in engine is SQLite"
                ));
            } else {
                u.to_string()
            }
        } else if let Some(p) = self.config.values.get("db.path") {
            p.clone()
        } else {
            ".sema/db.sqlite".to_string()
        };
        let conn = if target == ":memory:" || target.is_empty() {
            rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?
        } else {
            let pb = jail_path(&self.root, &target)?;
            if !is_builtin_db_path(&self.root, &pb) {
                if let Some(reason) = protected_write_reason(&self.root, &pb) {
                    return Err(reason);
                }
            }
            if let Some(dir) = pb.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            rusqlite::Connection::open(&pb).map_err(|e| e.to_string())?
        };
        self.db_conn = Some(conn);
        Ok(())
    }

    // --- ui: real terminal I/O (§3.6) ----------------------------------------
    pub(crate) fn ui_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let text = args
            .iter()
            .map(|v| v.display())
            .collect::<Vec<_>>()
            .join(" ");
        match op {
            "render" | "show" | "print" | "display" | "update" => {
                if !self.dbg_output("stdout", &format!("{text}\n")) {
                    println!("{text}");
                }
                Ok(Value::None)
            }
            "notify" | "alert" => {
                if !self.dbg_output("stderr", &format!("{text}\n")) {
                    eprintln!("{text}");
                }
                Ok(Value::None)
            }
            "prompt" | "input" => {
                if self.debug_protocol_active() {
                    return self.err_at(
                        ctx,
                        span,
                        "DebugInputUnavailable",
                        "interactive input is unavailable while DAP owns stdin",
                    );
                }
                use std::io::Write as _;
                print!("{text}");
                let _ = std::io::stdout().flush();
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
                Ok(Value::str(line.trim_end().to_string()))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'ui.{op}'"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("sema-native-path-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".sema/runs")).unwrap();
        root
    }

    #[test]
    fn protected_path_check_uses_resolved_path() {
        let root = root("traversal");
        let path = jail_path(&root, ".sema/x/../runs/forged/manifest.json").unwrap();
        assert!(protected_write_reason(&root, &path).is_some());
        assert!(protected_write_reason(&root, &jail_path(&root, ".sema").unwrap()).is_some());
        assert!(protected_write_reason(&root, &jail_path(&root, "sema.toml").unwrap()).is_some());
        assert!(protected_write_reason(&root, &jail_path(&root, ".").unwrap()).is_some());
        assert!(
            protected_write_reason(&root, &jail_path(&root, ".sema/cache/key.json").unwrap())
                .is_none()
        );
        assert!(
            protected_write_reason(&root, &jail_path(&root, ".sema/db.sqlite").unwrap()).is_some()
        );
        assert!(is_builtin_db_path(
            &root,
            &jail_path(&root, ".sema/db.sqlite").unwrap()
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sqlite_requires_explicit_text_for_arbitrary_precision_ints() {
        let value = Value::parse_integer("9223372036854775808").unwrap();
        assert!(to_sql(&value).unwrap_err().contains("signed 64-bit"));
    }

    #[test]
    fn sqlite_requires_explicit_records_or_text_for_rationals() {
        let value = Value::rational(1.into(), 3.into()).unwrap();
        let error = to_sql(&value).unwrap_err();
        assert!(error.contains("no exact rational storage class"), "{error}");
    }

    #[test]
    fn scoped_sql_resources_preserve_read_and_write_roles_or_fail_closed() {
        assert_eq!(
            db_sql_scopes("SELECT l.id FROM ledger_entries l JOIN tenants t ON t.id = l.tenant_id"),
            Some(SqlScopes {
                reads: vec!["ledger_entries".into(), "tenants".into()],
                writes: Vec::new(),
            })
        );
        assert_eq!(
            db_sql_scopes("INSERT INTO reports SELECT * FROM ledger_entries"),
            Some(SqlScopes {
                reads: vec!["ledger_entries".into()],
                writes: vec!["reports".into()],
            })
        );
        assert_eq!(
            db_sql_scopes("UPDATE ledger_entries SET amount = 0 FROM rates"),
            Some(SqlScopes {
                reads: vec!["rates".into()],
                writes: vec!["ledger_entries".into()],
            })
        );
        assert_eq!(
            db_sql_scopes("DELETE FROM ledger_entries USING tenants WHERE tenant_id = tenants.id"),
            Some(SqlScopes {
                reads: vec!["tenants".into()],
                writes: vec!["ledger_entries".into()],
            })
        );
        assert_eq!(
            db_sql_scopes("CREATE TABLE IF NOT EXISTS ledger_entries(id INTEGER)"),
            Some(SqlScopes {
                reads: Vec::new(),
                writes: vec!["ledger_entries".into()],
            })
        );
        for sql in [
            "WITH rows AS (SELECT * FROM blocked) SELECT * FROM rows",
            "SELECT * FROM \"quoted\"",
            "SELECT * FROM allowed, blocked",
            "SELECT * FROM allowed JOIN tenants ON allowed.id = tenants.id, blocked",
            "SELECT * FROM (SELECT * FROM blocked)",
            "SELECT * FROM allowed -- hidden target",
            "SELECT * FROM allowed; SELECT * FROM blocked",
            "SELECT 1",
            "CREATE INDEX idx ON blocked(id)",
            "ALTER TABLE allowed RENAME TO blocked",
            "UPDATE allowed JOIN blocked ON allowed.id = blocked.id SET allowed.n = 1",
            "SELECT * FROM ONLY blocked",
            "DELETE FROM ONLY blocked",
            "UPDATE OR REPLACE blocked SET n = 1",
        ] {
            assert_eq!(db_sql_scopes(sql), None, "{sql}");
        }
    }

    #[test]
    fn unresolved_sql_keeps_known_effect_roles() {
        assert_eq!(unresolved_sql_effects("SELECT 1"), (true, false));
        assert_eq!(
            unresolved_sql_effects("CREATE INDEX idx ON blocked(id)"),
            (false, true)
        );
        assert_eq!(
            unresolved_sql_effects("WITH rows AS (SELECT 1) SELECT * FROM rows"),
            (true, true)
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_aliases_cannot_bypass_jail_or_protection() {
        use std::os::unix::fs::symlink;

        let root = root("symlink");
        symlink(root.join(".sema/runs"), root.join("audit-alias")).unwrap();
        let path = jail_path(&root, "audit-alias/forged.json").unwrap();
        assert!(protected_write_reason(&root, &path).is_some());

        let outside = root.with_extension("outside");
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("outside-alias")).unwrap();
        assert!(jail_path(&root, "outside-alias/escaped.txt").is_err());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }
}
