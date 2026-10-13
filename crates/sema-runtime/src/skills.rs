//! Native skills + MCP (LANGUAGE §5.39).
//!
//! Skills and tools are first-class, with a tiny surface and full back-compat:
//!
//! - `skills.load(path)` / `skills.dir(path)` — load Markdown skills (YAML
//!   frontmatter + body, the de-facto format) as plain dicts. No new syntax.
//! - `skills.context([...])` — merge skills into one instruction block to inject
//!   into a model/prompt context.
//! - `skills.register(model, [...])` — attach skills to a model value's context.
//! - `mcp.tools(command)` — connect to an MCP server (stdio JSON-RPC), return its
//!   tool list; `mcp.call(command, tool, args)` — invoke one tool.
//! - `mcp.as_skills(command)` — expose an MCP server's tools *as skills*, so MCP
//!   and Markdown skills register through the exact same path.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use sema_core::span::Span;

use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{
    configure_managed_child, read_bounded_line, terminate_managed_child, ChildResourceMonitor,
    SANDBOX_MEMORY_BYTES,
};
use crate::value::{ModelVal, Value};

const MAX_SKILL_BYTES: u64 = 1 << 20;
const MAX_SKILL_DIRECTORY_BYTES: usize = 8 << 20;
const MAX_SKILL_DIRECTORY_ENTRIES: usize = 1024;
const MAX_SKILL_DIRECTORY_FILES: usize = 256;
const MAX_SKILL_CONTEXT_BYTES: usize = 8 << 20;
const MAX_SKILL_FRONTMATTER_FIELDS: usize = 128;
const MAX_MCP_RESPONSE_BYTES: usize = 8 << 20;
const MCP_RESPONSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

struct SkillFailure {
    kind: &'static str,
    message: String,
}

impl SkillFailure {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

/// Parse a Markdown skill: `---\n key: value ...\n---\n body`. Returns a dict
/// {name, description, instructions, source, <frontmatter keys...>}.
fn parse_skill(source: &str, text: &str) -> Result<Value, SkillFailure> {
    let mut map: BTreeMap<String, Value> = BTreeMap::new();
    let (front, body) = split_frontmatter(text)?;
    for (k, v) in front {
        if map.contains_key(&k) {
            return Err(SkillFailure::new(
                "SkillFormatError",
                format!("skill {source:?} has duplicate frontmatter key {k:?}"),
            ));
        }
        map.insert(k, Value::str(v));
    }
    map.entry("name".into())
        .or_insert_with(|| Value::str(default_name(source)));
    map.entry("description".into())
        .or_insert_with(|| Value::str(String::new()));
    map.insert("instructions".into(), Value::str(body.trim().to_string()));
    map.insert("source".into(), Value::str(source.to_string()));
    Ok(Value::dict(map))
}

fn default_name(source: &str) -> String {
    std::path::Path::new(source)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string())
}

fn split_frontmatter(text: &str) -> Result<(Vec<(String, String)>, String), SkillFailure> {
    let t = text.trim_start();
    if !t.starts_with("---") {
        return Ok((Vec::new(), text.to_string()));
    }
    let rest = t
        .strip_prefix("---\n")
        .or_else(|| t.strip_prefix("---\r\n"))
        .ok_or_else(|| {
            SkillFailure::new(
                "SkillFormatError",
                "skill frontmatter opening delimiter must occupy its own line",
            )
        })?;
    let mut front = Vec::new();
    let mut body_start = None;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        offset += line.len();
        if content == "---" {
            body_start = Some(offset);
            break;
        }
        let content = content.trim();
        if content.is_empty() {
            continue;
        }
        let (key, value) = content.split_once(':').ok_or_else(|| {
            SkillFailure::new(
                "SkillFormatError",
                format!("skill frontmatter line has no ':' separator: {content:?}"),
            )
        })?;
        let key = key.trim();
        if key.is_empty() {
            return Err(SkillFailure::new(
                "SkillFormatError",
                "skill frontmatter keys must not be empty",
            ));
        }
        front.push((key.to_string(), value.trim().trim_matches('"').to_string()));
        if front.len() > MAX_SKILL_FRONTMATTER_FIELDS {
            return Err(SkillFailure::new(
                "SkillResourceError",
                format!("skill frontmatter exceeds {MAX_SKILL_FRONTMATTER_FIELDS} fields"),
            ));
        }
    }
    let body_start = body_start.ok_or_else(|| {
        SkillFailure::new(
            "SkillFormatError",
            "skill frontmatter is missing its closing delimiter",
        )
    })?;
    Ok((front, rest[body_start..].to_string()))
}

fn normalized_skill_scope(raw: &str, kind: &str) -> Result<String, SkillFailure> {
    let path = Path::new(raw);
    if raw.is_empty() || raw.contains('\0') || path.is_absolute() {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("{kind} path must be a non-empty project-relative path"),
        ));
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(component) => normalized.push(component),
            Component::CurDir => {}
            _ => {
                return Err(SkillFailure::new(
                    "SkillPathError",
                    format!("{kind} path must not contain '..' or a platform prefix: {raw:?}"),
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Ok(".".to_string());
    }
    normalized.to_str().map(str::to_string).ok_or_else(|| {
        SkillFailure::new("SkillPathError", format!("{kind} path is not valid UTF-8"))
    })
}

fn open_skill_file(root: &Path, scope: &str) -> Result<File, SkillFailure> {
    let path = crate::config::confined_project_file(root, scope, "skill").map_err(|error| {
        SkillFailure::new("SkillPathError", error.replacen("ModelPathError: ", "", 1))
    })?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(&path).map_err(|error| {
        SkillFailure::new("SkillIoError", format!("open skill {scope:?}: {error}"))
    })?;
    let metadata = file.metadata().map_err(|error| {
        SkillFailure::new("SkillIoError", format!("inspect skill {scope:?}: {error}"))
    })?;
    if !metadata.is_file() {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill {scope:?} is not a regular file"),
        ));
    }
    if metadata.len() > MAX_SKILL_BYTES {
        return Err(SkillFailure::new(
            "SkillResourceError",
            format!(
                "skill {scope:?} is {} bytes; maximum is {MAX_SKILL_BYTES}",
                metadata.len()
            ),
        ));
    }
    let canonical_root = std::fs::canonicalize(root).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("resolve project root {}: {error}", root.display()),
        )
    })?;
    let final_target = std::fs::canonicalize(&path).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("re-resolve skill {scope:?}: {error}"),
        )
    })?;
    if !final_target.starts_with(&canonical_root) {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill {scope:?} changed to outside the project root"),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        let final_metadata = std::fs::metadata(&final_target).map_err(|error| {
            SkillFailure::new(
                "SkillPathError",
                format!("revalidate skill {scope:?}: {error}"),
            )
        })?;
        if metadata.dev() != final_metadata.dev() || metadata.ino() != final_metadata.ino() {
            return Err(SkillFailure::new(
                "SkillPathError",
                format!("skill {scope:?} changed while it was authorized"),
            ));
        }
    }
    Ok(file)
}

fn read_skill_file(root: &Path, scope: &str) -> Result<String, SkillFailure> {
    let file = open_skill_file(root, scope)?;
    let mut bytes = Vec::new();
    file.take(MAX_SKILL_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            SkillFailure::new("SkillIoError", format!("read skill {scope:?}: {error}"))
        })?;
    if bytes.len() as u64 > MAX_SKILL_BYTES {
        return Err(SkillFailure::new(
            "SkillResourceError",
            format!("skill {scope:?} grew beyond {MAX_SKILL_BYTES} bytes while being read"),
        ));
    }
    String::from_utf8(bytes).map_err(|error| {
        SkillFailure::new(
            "SkillEncodingError",
            format!("skill {scope:?} is not valid UTF-8: {error}"),
        )
    })
}

fn confined_skill_directory(root: &Path, scope: &str) -> Result<PathBuf, SkillFailure> {
    let canonical_root = std::fs::canonicalize(root).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("resolve project root {}: {error}", root.display()),
        )
    })?;
    let mut directory = canonical_root.clone();
    for component in Path::new(scope).components() {
        if let Component::Normal(component) = component {
            directory.push(component);
            let metadata = std::fs::symlink_metadata(&directory).map_err(|error| {
                SkillFailure::new(
                    "SkillIoError",
                    format!("inspect skill directory {scope:?}: {error}"),
                )
            })?;
            if metadata.file_type().is_symlink() {
                return Err(SkillFailure::new(
                    "SkillPathError",
                    format!("skill directory {scope:?} must not contain symlinks"),
                ));
            }
        }
    }
    let canonical = std::fs::canonicalize(&directory).map_err(|error| {
        SkillFailure::new(
            "SkillIoError",
            format!("resolve skill directory {scope:?}: {error}"),
        )
    })?;
    if !canonical.starts_with(&canonical_root) {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill directory {scope:?} escapes the project root"),
        ));
    }
    let metadata = std::fs::symlink_metadata(&canonical).map_err(|error| {
        SkillFailure::new(
            "SkillIoError",
            format!("inspect skill directory {scope:?}: {error}"),
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill directory {scope:?} is not a regular directory"),
        ));
    }
    Ok(canonical)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn confined_skill_directory_names(
    root: &Path,
    scope: &str,
    directory: &Path,
) -> Result<Vec<std::ffi::OsString>, SkillFailure> {
    use std::ffi::CStr;
    use std::os::fd::IntoRawFd;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    let handle = options.open(directory).map_err(|error| {
        SkillFailure::new(
            "SkillIoError",
            format!("open skill directory {scope:?}: {error}"),
        )
    })?;
    let opened = handle.metadata().map_err(|error| {
        SkillFailure::new(
            "SkillIoError",
            format!("inspect open skill directory {scope:?}: {error}"),
        )
    })?;
    if !opened.is_dir() {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill directory {scope:?} is no longer a directory"),
        ));
    }
    let canonical_root = std::fs::canonicalize(root).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("re-resolve project root {}: {error}", root.display()),
        )
    })?;
    let final_target = std::fs::canonicalize(directory).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("re-resolve skill directory {scope:?}: {error}"),
        )
    })?;
    if !final_target.starts_with(&canonical_root) {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill directory {scope:?} changed to outside the project root"),
        ));
    }
    let final_metadata = std::fs::metadata(&final_target).map_err(|error| {
        SkillFailure::new(
            "SkillPathError",
            format!("revalidate skill directory {scope:?}: {error}"),
        )
    })?;
    if opened.dev() != final_metadata.dev() || opened.ino() != final_metadata.ino() {
        return Err(SkillFailure::new(
            "SkillPathError",
            format!("skill directory {scope:?} changed while it was authorized"),
        ));
    }
    let descriptor = handle.into_raw_fd();
    // SAFETY: fdopendir takes ownership of this valid directory descriptor. On
    // failure it does not close it, so that branch closes it explicitly.
    let stream = unsafe { libc::fdopendir(descriptor) };
    if stream.is_null() {
        // SAFETY: fdopendir failed, so ownership of the valid descriptor remains here.
        unsafe { libc::close(descriptor) };
        return Err(SkillFailure::new(
            "SkillIoError",
            format!(
                "open directory stream for skill directory {scope:?}: {}",
                std::io::Error::last_os_error()
            ),
        ));
    }
    struct DirectoryStream(*mut libc::DIR);
    impl Drop for DirectoryStream {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a successful fdopendir call and is
            // owned by this guard exactly once.
            unsafe { libc::closedir(self.0) };
        }
    }
    let stream = DirectoryStream(stream);
    let mut names = Vec::new();
    loop {
        #[cfg(target_os = "linux")]
        // SAFETY: libc exposes this thread-local errno pointer for the current thread.
        let errno = unsafe { libc::__errno_location() };
        #[cfg(target_os = "macos")]
        // SAFETY: libc exposes this thread-local errno pointer for the current thread.
        let errno = unsafe { libc::__error() };
        // SAFETY: errno belongs to this thread and the directory stream remains owned.
        unsafe { *errno = 0 };
        // SAFETY: stream is a live DIR pointer; readdir's result is consumed
        // before the next call and never retained as a borrowed pointer.
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            // SAFETY: errno remains the current thread's valid errno pointer.
            let code = unsafe { *errno };
            if code == 0 {
                break;
            }
            return Err(SkillFailure::new(
                "SkillIoError",
                format!(
                    "enumerate skill directory {scope:?}: {}",
                    std::io::Error::from_raw_os_error(code)
                ),
            ));
        }
        // SAFETY: POSIX guarantees d_name is NUL-terminated in this live dirent.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if matches!(name, b"." | b"..") {
            continue;
        }
        if names.len() >= MAX_SKILL_DIRECTORY_ENTRIES {
            return Err(SkillFailure::new(
                "SkillResourceError",
                format!("skill directory {scope:?} exceeds {MAX_SKILL_DIRECTORY_ENTRIES} entries"),
            ));
        }
        names.push(std::ffi::OsString::from_vec(name.to_vec()));
    }
    Ok(names)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn confined_skill_directory_names(
    _root: &Path,
    scope: &str,
    directory: &Path,
) -> Result<Vec<std::ffi::OsString>, SkillFailure> {
    let entries = std::fs::read_dir(directory).map_err(|error| {
        SkillFailure::new(
            "SkillIoError",
            format!("read skill directory {scope:?}: {error}"),
        )
    })?;
    let mut names = Vec::new();
    for entry in entries {
        if names.len() >= MAX_SKILL_DIRECTORY_ENTRIES {
            return Err(SkillFailure::new(
                "SkillResourceError",
                format!("skill directory {scope:?} exceeds {MAX_SKILL_DIRECTORY_ENTRIES} entries"),
            ));
        }
        names.push(
            entry
                .map_err(|error| {
                    SkillFailure::new(
                        "SkillIoError",
                        format!("enumerate skill directory {scope:?}: {error}"),
                    )
                })?
                .file_name(),
        );
    }
    Ok(names)
}

fn load_skill_directory(root: &Path, scope: &str) -> Result<Vec<Value>, SkillFailure> {
    let directory = confined_skill_directory(root, scope)?;
    let mut names = confined_skill_directory_names(root, scope, &directory)?;
    names.retain(|name| {
        Path::new(name)
            .extension()
            .is_some_and(|extension| extension == "md")
    });
    if names.len() > MAX_SKILL_DIRECTORY_FILES {
        return Err(SkillFailure::new(
            "SkillResourceError",
            format!("skill directory {scope:?} exceeds {MAX_SKILL_DIRECTORY_FILES} Markdown files"),
        ));
    }
    names.sort();
    let mut loaded = Vec::with_capacity(names.len());
    let mut total_bytes = 0_usize;
    for name in names {
        let name = name.to_str().ok_or_else(|| {
            SkillFailure::new(
                "SkillPathError",
                format!("skill directory {scope:?} contains a non-UTF-8 Markdown filename"),
            )
        })?;
        let child_scope = if scope == "." {
            name.to_string()
        } else {
            format!("{scope}/{name}")
        };
        let text = read_skill_file(root, &child_scope)?;
        total_bytes = total_bytes.checked_add(text.len()).ok_or_else(|| {
            SkillFailure::new("SkillResourceError", "skill directory byte count overflow")
        })?;
        if total_bytes > MAX_SKILL_DIRECTORY_BYTES {
            return Err(SkillFailure::new(
                "SkillResourceError",
                format!(
                    "skill directory {scope:?} exceeds {MAX_SKILL_DIRECTORY_BYTES} content bytes"
                ),
            ));
        }
        loaded.push(parse_skill(&child_scope, &text)?);
    }
    Ok(loaded)
}

fn skill_context_field<'a>(
    skill: &'a DictVal,
    name: &str,
    required: bool,
) -> Result<&'a str, SkillFailure> {
    match skill.get(name) {
        Some(Value::Str(value)) => Ok(value),
        None if !required => Ok(""),
        None => Err(SkillFailure::new(
            "SkillFormatError",
            format!("skill context entry is missing string field {name:?}"),
        )),
        Some(value) => Err(SkillFailure::new(
            "SkillTypeError",
            format!(
                "skill context field {name:?} must be a string, got {}",
                value.type_name()
            ),
        )),
    }
}

/// Render a list of skill dicts into one instruction block for a model context.
fn skills_context(skills: &[Value]) -> Result<String, SkillFailure> {
    if skills.len() > MAX_SKILL_DIRECTORY_FILES {
        return Err(SkillFailure::new(
            "SkillResourceError",
            format!("skill context exceeds {MAX_SKILL_DIRECTORY_FILES} skills"),
        ));
    }
    let mut out = String::from("# Available skills\n");
    for s in skills {
        let Value::Dict(d) = s else {
            return Err(SkillFailure::new(
                "SkillTypeError",
                format!("skill context entries must be dicts, got {}", s.type_name()),
            ));
        };
        let d = d.borrow();
        let name = skill_context_field(&d, "name", true)?;
        let description = skill_context_field(&d, "description", false)?;
        let instructions = skill_context_field(&d, "instructions", true)?;
        for part in ["\n## ", name, "\n", description, "\n\n", instructions, "\n"] {
            let next = out.len().checked_add(part.len()).ok_or_else(|| {
                SkillFailure::new("SkillResourceError", "skill context byte count overflow")
            })?;
            if next > MAX_SKILL_CONTEXT_BYTES {
                return Err(SkillFailure::new(
                    "SkillResourceError",
                    format!("skill context exceeds {MAX_SKILL_CONTEXT_BYTES} bytes"),
                ));
            }
            out.push_str(part);
        }
    }
    Ok(out)
}

fn skill_list(value: Option<&Value>) -> Result<Vec<Value>, SkillFailure> {
    match value {
        Some(Value::List(skills)) => {
            let skills = skills.borrow();
            if skills.len() > MAX_SKILL_DIRECTORY_FILES {
                return Err(SkillFailure::new(
                    "SkillResourceError",
                    format!("skill list exceeds {MAX_SKILL_DIRECTORY_FILES} entries"),
                ));
            }
            Ok(skills.clone())
        }
        Some(value) => Err(SkillFailure::new(
            "SkillTypeError",
            format!(
                "skills must be supplied as a list, got {}",
                value.type_name()
            ),
        )),
        None => Err(SkillFailure::new(
            "SkillTypeError",
            "skills argument is required",
        )),
    }
}

fn exact_skill_args(args: &[Value], op: &str, count: usize) -> Result<(), SkillFailure> {
    if args.len() == count {
        Ok(())
    } else {
        Err(SkillFailure::new(
            "TypeError",
            format!(
                "skills.{op} expects exactly {count} positional arguments, got {}",
                args.len()
            ),
        ))
    }
}

fn skill_path_arg(args: &[Value], op: &str) -> Result<String, SkillFailure> {
    exact_skill_args(args, op, 1)?;
    let Value::Str(raw) = &args[0] else {
        return Err(SkillFailure::new(
            "TypeError",
            format!(
                "skills.{op} path must be a string, got {}",
                args[0].type_name()
            ),
        ));
    };
    normalized_skill_scope(raw, "skill")
}

impl Interp {
    pub(crate) fn skills_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        if !kwargs.is_empty() {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("skills.{op} does not accept keyword arguments"),
            );
        }
        match op {
            "load" => {
                let scope = match skill_path_arg(&args, op) {
                    Ok(scope) => scope,
                    Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                };
                self.check_effect_op_scoped(ctx, span, "fs.read", &scope)?;
                match read_skill_file(&self.root, &scope)
                    .and_then(|text| parse_skill(&scope, &text))
                {
                    Ok(skill) => Ok(skill),
                    Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                }
            }
            "dir" => {
                let scope = match skill_path_arg(&args, op) {
                    Ok(scope) => scope,
                    Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                };
                self.check_effect_op_scoped(ctx, span, "fs.read", &scope)?;
                match load_skill_directory(&self.root, &scope) {
                    Ok(skills) => Ok(Value::list(skills)),
                    Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                }
            }
            "context" => {
                if let Err(error) = exact_skill_args(&args, op, 1) {
                    return self.err_at(ctx, span, error.kind, &error.message);
                }
                let skills = match skill_list(args.first()) {
                    Ok(skills) => skills,
                    Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                };
                match skills_context(&skills) {
                    Ok(context) => Ok(Value::str(context)),
                    Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                }
            }
            "register" => {
                // skills.register(model, skills) — attach the merged context to a
                // model value so its invocations carry the skills.
                if let Err(error) = exact_skill_args(&args, op, 2) {
                    return self.err_at(ctx, span, error.kind, &error.message);
                }
                let Value::Model(model) = &args[0] else {
                    return self.err_at(
                        ctx,
                        span,
                        "SkillTypeError",
                        &format!(
                            "skills.register expects a model as its first argument, got {}",
                            args[0].type_name()
                        ),
                    );
                };
                let skills = match skill_list(args.get(1)) {
                    Ok(skills) => skills,
                    Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                };
                let context = match skills_context(&skills) {
                    Ok(context) => context,
                    Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                };
                let mut cfg = match &*model.config.borrow() {
                    Some(Value::Dict(d)) => d.borrow().clone(),
                    _ => DictVal::new(),
                };
                if let Err(error) =
                    cfg.try_insert_string("skills_context".into(), Value::str(context))
                {
                    return self.err_at(ctx, span, "SkillResourceError", &error.to_string());
                }
                if let Err(error) =
                    cfg.try_insert_string("skills_count".into(), Value::Int(skills.len() as i64))
                {
                    return self.err_at(ctx, span, "SkillResourceError", &error.to_string());
                }
                let new = ModelVal {
                    name: model.name.clone(),
                    id: model.id.clone(),
                    role: model.role.clone(),
                    identity: model.identity.clone(),
                    config: RefCell::new(Some(Value::Dict(Rc::new(RefCell::new(cfg))))),
                };
                Ok(Value::Model(Rc::new(new)))
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown skills.{op}")),
        }
    }

    fn mcp_session_mut(&mut self, id: usize) -> Option<&mut McpSession> {
        self.mcp_sessions.get_mut(id).and_then(|s| s.as_mut())
    }

    /// Prepare the only command shape accepted by the MCP spawn boundary.
    /// Command policy and governed confinement are decided before any child can
    /// be created; callers cannot pass an unchecked command to `spawn`.
    fn prepare_mcp_command(&mut self, ctx: &Ctx, span: Span, cmd: &str) -> ExecResult<McpCommand> {
        let (program, argv) = match parse_mcp_command(cmd) {
            Ok(command) => command,
            Err(error) => return self.err_at(ctx, span, "McpError", &error),
        };
        if let Some(reason) = self.denied_command_reason(&program, &argv) {
            return self.err_at(ctx, span, "Denied", &reason);
        }
        match self.sandbox_command(program, argv) {
            Ok(command) => Ok(McpCommand {
                program: command.program,
                argv: command.argv,
                scratch: command.scratch,
            }),
            Err(reason) => self.err_at(ctx, span, "Denied", &reason),
        }
    }

    pub(crate) fn mcp_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "tools" => {
                // Session handle (Int) → reuse the open connection; else one-shot.
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    return match self.mcp_session_mut(id).map(|s| s.tools()) {
                        Some(Ok(t)) => Ok(t),
                        Some(Err(e)) => self.err_at(ctx, span, "McpError", &e),
                        None => self.err_at(
                            ctx,
                            span,
                            "McpError",
                            &format!("no open MCP session #{id}"),
                        ),
                    };
                }
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let command = self.prepare_mcp_command(ctx, span, &cmd)?;
                let result = mcp_list_tools(&self.root, &command);
                self.release_sandbox_scratch(command.scratch.as_deref());
                match result {
                    Ok(tools) => Ok(tools),
                    Err(e) => self.err_at(ctx, span, "McpError", &e),
                }
            }
            "connect" => {
                // Open a persistent session; return its handle id (§5.42).
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let command = self.prepare_mcp_command(ctx, span, &cmd)?;
                match McpSession::connect(&self.root, &command) {
                    Ok(s) => {
                        let id = self.mcp_sessions.len();
                        self.mcp_sessions.push(Some(s));
                        Ok(Value::Int(id as i64))
                    }
                    Err(e) => {
                        self.release_sandbox_scratch(command.scratch.as_deref());
                        self.err_at(ctx, span, "McpError", &format!("connect {cmd}: {e}"))
                    }
                }
            }
            "close" => {
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    if let Some(slot) = self.mcp_sessions.get_mut(id) {
                        if let Some(s) = slot.take() {
                            let scratch = s.close();
                            self.release_sandbox_scratch(scratch.as_deref());
                        }
                    }
                }
                Ok(Value::None)
            }
            "call" => {
                // Session handle (Int) → reuse; else one-shot spawn (back-compat).
                if let Some(Value::Int(id)) = args.first() {
                    let id = *id as usize;
                    let tool = args.get(1).map(Value::text).unwrap_or_default();
                    let arg_json = match encode_mcp_args(args.get(2)) {
                        Ok(encoded) => encoded,
                        Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                    };
                    return match self.mcp_session_mut(id).map(|s| s.call(&tool, &arg_json)) {
                        Some(Ok(v)) => Ok(v),
                        Some(Err(e)) => self.err_at(ctx, span, "McpError", &e),
                        None => self.err_at(
                            ctx,
                            span,
                            "McpError",
                            &format!("no open MCP session #{id}"),
                        ),
                    };
                }
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let tool = args.get(1).map(Value::text).unwrap_or_default();
                let arg_json = match encode_mcp_args(args.get(2)) {
                    Ok(encoded) => encoded,
                    Err(error) => return self.err_at(ctx, span, "JsonError", &error),
                };
                let command = self.prepare_mcp_command(ctx, span, &cmd)?;
                let result = mcp_call_tool(&self.root, &command, &tool, &arg_json);
                self.release_sandbox_scratch(command.scratch.as_deref());
                match result {
                    Ok(v) => Ok(v),
                    Err(e) => self.err_at(ctx, span, "McpError", &e),
                }
            }
            "as_skills" => {
                // Expose an MCP server's tools as skill dicts, so they register
                // through the same skills.register path (uniform surface).
                let cmd = args.first().map(Value::text).unwrap_or_default();
                let command = self.prepare_mcp_command(ctx, span, &cmd)?;
                let result = mcp_list_tools(&self.root, &command);
                self.release_sandbox_scratch(command.scratch.as_deref());
                let tools = result.map_err(|e| {
                    crate::errors::Flow::Error(crate::errors::RtError::new("McpError", &e))
                })?;
                let mut out = Vec::new();
                if let Value::List(items) = &tools {
                    for t in items.borrow().iter() {
                        if let Value::Dict(d) = t {
                            let d = d.borrow();
                            let name = d.get("name").map(Value::text).unwrap_or_default();
                            let desc = d.get("description").map(Value::text).unwrap_or_default();
                            let mut m: BTreeMap<String, Value> = BTreeMap::new();
                            m.insert("name".into(), Value::str(format!("mcp:{name}")));
                            m.insert("description".into(), Value::str(desc.clone()));
                            m.insert(
                                "instructions".into(),
                                Value::str(format!("MCP tool `{name}` ({cmd}): {desc}")),
                            );
                            m.insert("source".into(), Value::str(format!("mcp://{cmd}")));
                            out.push(Value::dict(m));
                        }
                    }
                }
                Ok(Value::list(out))
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown mcp.{op}")),
        }
    }
}

fn encode_mcp_args(value: Option<&Value>) -> Result<String, String> {
    value.map_or_else(
        || Ok("{}".to_string()),
        |value| {
            crate::value::reject_rational_boundary(value, "MCP JSON-RPC")?;
            crate::value::reject_typed_map_boundary(value, "MCP JSON-RPC")?;
            crate::json::try_to_json(value).map_err(|error| error.to_string())
        },
    )
}

// ---- minimal MCP stdio JSON-RPC client ------------------------------------

struct McpCommand {
    program: String,
    argv: Vec<String>,
    scratch: Option<PathBuf>,
}

fn parse_mcp_command(cmd: &str) -> Result<(String, Vec<String>), String> {
    let mut parts = cmd.split_whitespace();
    let program = parts.next().ok_or("empty mcp command")?.to_string();
    Ok((program, parts.map(str::to_string).collect()))
}

struct McpChild {
    child: Option<std::process::Child>,
    resource_monitor: Option<ChildResourceMonitor>,
    scratch: Option<PathBuf>,
}

impl McpChild {
    fn spawn(root: &std::path::Path, command: &McpCommand) -> Result<Self, String> {
        let mut process = std::process::Command::new(&command.program);
        process
            .args(&command.argv)
            .current_dir(root)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        configure_managed_child(&mut process, command.scratch.is_some());
        let mut child = process
            .spawn()
            .map_err(|error| format!("spawn {}: {error}", command.program))?;
        let resource_monitor = match ChildResourceMonitor::start(
            child.id(),
            "MCP server",
            command.scratch.clone(),
            command.scratch.as_ref().map(|_| SANDBOX_MEMORY_BYTES),
        ) {
            Ok(monitor) => monitor,
            Err(error) => {
                terminate_managed_child(&mut child);
                return Err(error.to_string());
            }
        };
        Ok(Self {
            child: Some(child),
            resource_monitor,
            scratch: command.scratch.clone(),
        })
    }

    fn take_stdin(&mut self) -> Option<std::process::ChildStdin> {
        self.child.as_mut()?.stdin.take()
    }

    fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.child.as_mut()?.stdout.take()
    }

    fn resource_failure(&self) -> Option<String> {
        self.resource_monitor
            .as_ref()
            .and_then(ChildResourceMonitor::failure)
            .map(|error| error.to_string())
    }

    fn stop(&mut self) {
        if let Some(monitor) = &mut self.resource_monitor {
            monitor.stop();
        }
        if let Some(mut child) = self.child.take() {
            terminate_managed_child(&mut child);
        }
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Run the MCP initialize handshake and return the parsed result of `method`.
fn mcp_rpc(
    root: &std::path::Path,
    command: &McpCommand,
    method: &str,
    params: &str,
) -> Result<Value, String> {
    let mut session = McpSession::connect(root, command)?;
    session.rpc(method, params)
}

fn mcp_list_tools(root: &std::path::Path, command: &McpCommand) -> Result<Value, String> {
    let result = mcp_rpc(root, command, "tools/list", "{}")?;
    if let Value::Dict(d) = &result {
        if let Some(tools) = d.borrow().get("tools") {
            return Ok(tools.clone());
        }
    }
    Ok(Value::list(Vec::new()))
}

fn mcp_call_tool(
    root: &std::path::Path,
    command: &McpCommand,
    tool: &str,
    arg_json: &str,
) -> Result<Value, String> {
    let params = format!(r#"{{"name":"{tool}","arguments":{arg_json}}}"#);
    mcp_rpc(root, command, "tools/call", &params)
}

// ---- persistent MCP session (§5.42) ---------------------------------------

/// A live MCP server connection kept open across many `tools/call`s — no
/// per-call spawn. Held in the interpreter's session registry; the child is
/// killed on `close` (or when the registry drops at program end).
pub struct McpSession {
    child: McpChild,
    stdin: std::process::ChildStdin,
    reader: Option<BufReader<std::process::ChildStdout>>,
    next_id: u64,
}

impl McpSession {
    /// Spawn a server, run the initialize handshake, and return the session.
    fn connect(root: &std::path::Path, command: &McpCommand) -> Result<McpSession, String> {
        let mut child = McpChild::spawn(root, command)?;
        let mut stdin = child.take_stdin().ok_or("no stdin")?;
        let stdout = child.take_stdout().ok_or("no stdout")?;
        let reader = BufReader::new(stdout);
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"sema","version":"0.1"}}}"#;
        writeln!(stdin, "{init}").map_err(|e| e.to_string())?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .map_err(|e| e.to_string())?;
        stdin.flush().ok();
        let (reader, _) = read_result_with_deadline(&mut child, reader, 1)?;
        Ok(McpSession {
            child,
            stdin,
            reader: Some(reader),
            next_id: 2,
        })
    }

    fn rpc(&mut self, method: &str, params: &str) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        writeln!(
            self.stdin,
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#
        )
        .map_err(|e| e.to_string())?;
        self.stdin.flush().ok();
        let reader = self.reader.take().ok_or("mcp response reader is closed")?;
        match read_result_with_deadline(&mut self.child, reader, id) {
            Ok((reader, result)) => {
                self.reader = Some(reader);
                Ok(result)
            }
            Err(error) => {
                self.child.stop();
                Err(error)
            }
        }
    }

    pub fn tools(&mut self) -> Result<Value, String> {
        let result = self.rpc("tools/list", "{}")?;
        if let Value::Dict(d) = &result {
            if let Some(tools) = d.borrow().get("tools") {
                return Ok(tools.clone());
            }
        }
        Ok(Value::list(Vec::new()))
    }

    pub fn call(&mut self, tool: &str, arg_json: &str) -> Result<Value, String> {
        let params = format!(r#"{{"name":"{tool}","arguments":{arg_json}}}"#);
        self.rpc("tools/call", &params)
    }

    /// Stop the owned child and its managed process group exactly once.
    pub fn stop(&mut self) {
        self.child.stop();
    }

    pub fn close(mut self) -> Option<PathBuf> {
        self.stop();
        self.child.scratch.take()
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read_result_with_deadline(
    child: &mut McpChild,
    mut reader: BufReader<std::process::ChildStdout>,
    id: u64,
) -> Result<(BufReader<std::process::ChildStdout>, Value), String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let reader_thread = std::thread::Builder::new()
        .name("sema-mcp-response".into())
        .spawn(move || {
            let result = read_matching_response(&mut reader, id);
            let _ = sender.send((reader, result));
        })
        .map_err(|error| format!("spawn MCP response reader: {error}"))?;
    match receiver.recv_timeout(MCP_RESPONSE_TIMEOUT) {
        Ok((reader, result)) => {
            reader_thread
                .join()
                .map_err(|_| "MCP response reader panicked".to_string())?;
            if let Some(error) = child.resource_failure() {
                return Err(error);
            }
            let line = result?;
            Ok((reader, decode_mcp_result(&line, id)?))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            child.stop();
            // A descendant may still own stdout on platforms without process-group
            // termination. Detach the reader so the response deadline stays hard.
            Err(format!(
                "MCP response exceeded {} ms",
                MCP_RESPONSE_TIMEOUT.as_millis()
            ))
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            child.stop();
            let _ = reader_thread.join();
            Err("MCP response reader disconnected".into())
        }
    }
}

fn read_matching_response(reader: &mut impl BufRead, id: u64) -> Result<String, String> {
    for _ in 0..1024 {
        let line =
            read_bounded_line(reader, MAX_MCP_RESPONSE_BYTES).map_err(|error| error.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(Value::Dict(fields)) = crate::json::parse(trimmed) {
            if fields.borrow().get("id").and_then(|value| value.as_f64()) == Some(id as f64) {
                return Ok(line);
            }
        }
    }
    Err("no matching MCP response".into())
}

fn decode_mcp_result(line: &str, id: u64) -> Result<Value, String> {
    let Value::Dict(fields) = crate::json::parse(line.trim()).map_err(|error| error.to_string())?
    else {
        return Err("matching MCP response is not an object".into());
    };
    if fields.borrow().get("id").and_then(|value| value.as_f64()) != Some(id as f64) {
        return Err("MCP response id changed during decoding".into());
    }
    let result = fields
        .borrow()
        .get("result")
        .cloned()
        .unwrap_or(Value::None);
    crate::value::reject_rational_boundary(&result, "MCP JSON-RPC")?;
    crate::value::reject_typed_map_boundary(&result, "MCP JSON-RPC")?;
    Ok(result)
}

/// Read line-delimited JSON-RPC responses until the one matching `id`.
#[cfg(test)]
fn read_result<R: BufRead>(reader: &mut R, id: u64) -> Result<Value, String> {
    let line = read_matching_response(reader, id)?;
    decode_mcp_result(&line, id)
}

#[cfg(test)]
mod tests {
    use num_bigint::BigInt;

    use super::*;

    #[cfg(unix)]
    fn session_fixture(tag: &str) -> (std::path::PathBuf, McpCommand) {
        let root =
            std::env::temp_dir().join(format!("sema-mcp-session-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("server.sh"),
            "while IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*)\n      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}'\n      ;;\n  esac\ndone\n",
        )
        .unwrap();
        let command = McpCommand {
            program: "/bin/sh".to_string(),
            argv: vec!["server.sh".to_string()],
            scratch: None,
        };
        (root, command)
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[test]
    fn mcp_json_rpc_rejects_outbound_and_inbound_rationals() {
        let rational = Value::rational(BigInt::from(1), BigInt::from(2)).unwrap();
        let outbound = Value::dict(BTreeMap::from([("value".to_string(), rational)]));
        let error = encode_mcp_args(Some(&outbound)).unwrap_err();
        assert!(
            error.contains("does not understand exact rational"),
            "{error}"
        );

        let response = b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"$sema.codec\":1,\"$sema.type\":\"rational\",\"$sema.value\":{\"numerator\":\"1\",\"denominator\":\"2\"}}}\n";
        let error = read_result(&mut &response[..], 7).unwrap_err();
        assert!(
            error.contains("does not understand exact rational"),
            "{error}"
        );

        let mut typed = crate::dict::DictVal::new();
        typed
            .try_insert(Value::Int(1), Value::str("value"))
            .unwrap();
        let typed = Value::Dict(Rc::new(RefCell::new(typed)));
        let error = encode_mcp_args(Some(&typed)).unwrap_err();
        assert!(error.contains("string-keyed"), "{error}");

        let response = b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"$sema.codec\":2,\"$sema.type\":\"map\",\"$sema.value\":[[[\"int\",1],\"value\"]]}}\n";
        let error = read_result(&mut &response[..], 7).unwrap_err();
        assert!(error.contains("string-keyed"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn mcp_session_stop_is_idempotent_and_reaps_direct_child() {
        let (root, command) = session_fixture("stop");
        let mut session = McpSession::connect(&root, &command).unwrap();
        let pid = session.child.child.as_ref().unwrap().id();
        session.stop();
        session.stop();
        assert!(session.child.child.is_none());
        assert!(!process_exists(pid), "MCP direct child {pid} survived stop");
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn mcp_session_drop_reaps_direct_child() {
        let (root, command) = session_fixture("drop");
        let pid = {
            let session = McpSession::connect(&root, &command).unwrap();
            session.child.child.as_ref().unwrap().id()
        };
        assert!(!process_exists(pid), "MCP direct child {pid} survived drop");
        let _ = std::fs::remove_dir_all(root);
    }
}
