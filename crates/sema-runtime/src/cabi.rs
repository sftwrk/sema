//! Sema ↔ C ABI bridge for `c.abi` declarative bridges (§5.10).
//!
//! Loads the bridge's native library via `libloading` and calls the declared
//! `symbol` through a declaration-derived typed trampoline. Prebuilt libraries
//! require a SHA-256 and are copied from verified bytes into a private artifact;
//! source bridges compile one preprocessed in-memory snapshot into a private
//! artifact. Loaded libraries are reused only in this interpreter. No persistent
//! pathname cache is trusted: portable `dlopen` cannot atomically bind a digest
//! verification to the file it opens.
//!
//! Supported argument shapes (derived from the Sema signature), enough for the
//! numeric kernels the language expresses natively; anything else errors loudly
//! rather than fabricating a value:
//!   - one or two float vectors (`Embedding` / `list[f32]`) of equal length,
//!     passed as `(ptr…, size_t len)`, returning `f32`/`f64`;
//!   - one to three homogeneous scalar `f64 -> f64` or `i64 -> i64` args.
//!
//! A malicious process running as the same OS user can inspect or mutate this
//! process and its private files; defending that actor requires process/UID
//! isolation. Private unique artifacts remove stale/shared-cache and ordinary
//! concurrent-build races, not same-UID code injection.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use num_traits::ToPrimitive;
use sha2::{Digest, Sha256};

use sema_core::ast::{FnDef, ParamKind, Type, TypeKind};
use sema_core::span::Span;

use crate::interop::{BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::value::Value;

/// A loaded C shared library. The `libloading::Library` is kept alive for the
/// interpreter's lifetime so returned symbols stay valid.
pub struct CLib {
    lib: libloading::Library,
}

#[cfg(target_os = "macos")]
const DYLIB_EXT: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const DYLIB_EXT: &str = "so";
#[cfg(windows)]
const DYLIB_EXT: &str = "dll";
static NEXT_NATIVE_BUILD: AtomicU64 = AtomicU64::new(0);

struct PreparedC {
    cc: String,
    compiler_identity: Vec<u8>,
    snapshot: Vec<u8>,
}

#[derive(Debug)]
enum PrepareCError {
    Unavailable(String),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VectorType {
    Embedding,
    ListF32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FloatReturn {
    F32,
    F64,
}

#[derive(Debug, PartialEq, Eq)]
enum CSignature {
    Vectors {
        params: Vec<VectorType>,
        ret: FloatReturn,
    },
    F64Scalars(usize),
    I64Scalars(usize),
}

enum CArgs {
    Vectors(Vec<Vec<f32>>),
    F64(Vec<f64>),
    I64(Vec<i64>),
}

impl Interp {
    /// Run a `c.abi` bridge export against the real native library.
    pub(crate) fn c_bridge_call(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        def: &FnDef,
        span: Span,
    ) -> BridgeOutcome {
        let signature = match c_signature(def) {
            Ok(signature) => signature,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!("{name}: {error}"),
                ))
            }
        };
        let args = match marshal_c_args(&signature, params) {
            Ok(args) => args,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!("{name}: {error}"),
                ))
            }
        };
        let lib = match self.resolve_c_lib(ctx, target, span) {
            Ok(l) => l,
            Err(o) => return o,
        };
        let symbol = target.symbol.clone().unwrap_or_else(|| name.to_string());
        self.journal.record(
            "bridge.call",
            &[
                ("lang", "c".into()),
                ("fn", name.to_string()),
                ("symbol", symbol.clone()),
            ],
        );
        let call = unsafe { call_c_symbol(&lib.lib, symbol.as_bytes(), &signature, &args) };
        match call {
            Ok(value) => BridgeOutcome::Value(value),
            Err(e) => {
                BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &format!("{name}: {e}")))
            }
        }
    }

    /// Resolve, build if needed, and load a private copy of the native library.
    fn resolve_c_lib(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        span: Span,
    ) -> Result<Rc<CLib>, BridgeOutcome> {
        if let Some((link, want_sha)) = &target.link {
            let p = self.root.join(link);
            let is_dynamic = p.extension().map(|e| e == DYLIB_EXT).unwrap_or(false);
            if p.exists() && is_dynamic {
                let Some(want) = want_sha else {
                    return Err(BridgeOutcome::Error(self.flow_err(
                        ctx,
                        span,
                        "CAbiError",
                        "prebuilt C libraries require an explicit sha256",
                    )));
                };
                let bytes = read_verified_sha256(&p, want).map_err(|error| {
                    BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error))
                })?;
                let key = format!("prebuilt:{}", sha256(&bytes));
                return self.load_private_c_bytes(ctx, &key, &bytes, span);
            }
        }

        let src = match self.c_source_for(target) {
            Some(s) if s.exists() => s,
            _ => {
                return Err(BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!(
                        "c bridge {}: no C source (.c) found for {:?}",
                        target.cache_id, target.from
                    ),
                )))
            }
        };
        let prepared = match prepare_c(&src, std::env::consts::ARCH) {
            Ok(prepared) => prepared,
            Err(PrepareCError::Unavailable(error)) => {
                return Err(BridgeOutcome::Unavailable(error))
            }
            Err(PrepareCError::Failed(error)) => {
                return Err(BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &error,
                )))
            }
        };
        let key = native_build_key(&self.root, &src, std::env::consts::ARCH, &prepared);
        if let Some(lib) = self.c_libs.get(&key) {
            return Ok(lib.clone());
        }
        let bytes = self.compile_c(ctx, &src, &prepared, span)?;
        self.load_private_c_bytes(ctx, &key, &bytes, span)
    }

    /// The C source file for a bridge: `from "…c"` directly, or the `.c` sibling
    /// of a `from "…h"` header / a `link` archive.
    fn c_source_for(&self, target: &BridgeTarget) -> Option<PathBuf> {
        for cand in [
            target.from.as_deref(),
            target.link.as_ref().map(|(p, _)| p.as_str()),
        ]
        .into_iter()
        .flatten()
        {
            let p = self.root.join(cand);
            if p.extension().map(|e| e == "c").unwrap_or(false) {
                return Some(p);
            }
            let c = p.with_extension("c");
            if c.exists() {
                return Some(c);
            }
        }
        None
    }

    fn compile_c(
        &mut self,
        ctx: &Ctx,
        src: &Path,
        prepared: &PreparedC,
        span: Span,
    ) -> Result<Vec<u8>, BridgeOutcome> {
        let dir = private_artifact_dir()
            .map_err(|error| BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error)))?;
        let out = dir.join(format!("compiler-output.{DYLIB_EXT}"));
        let mut cmd = std::process::Command::new(&prepared.cc);
        cmd.arg("-x")
            .arg("c")
            .arg("-O2")
            .arg("-fPIC")
            .arg("-shared");
        add_target_args(&mut cmd, std::env::consts::ARCH, true);
        cmd.arg("-o")
            .arg(&out)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.journal.record(
            "bridge.compile",
            &[
                ("cc", prepared.cc.clone()),
                ("src", src.display().to_string()),
            ],
        );
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) => {
                cleanup_private_dir(&dir);
                return Err(BridgeOutcome::Unavailable(format!(
                    "C compiler ({}) unavailable: {error}",
                    prepared.cc
                )));
            }
        };
        let write_result = child
            .stdin
            .take()
            .ok_or_else(|| "C compiler stdin unavailable".to_string())
            .and_then(|mut stdin| {
                stdin
                    .write_all(&prepared.snapshot)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = write_result {
            let _ = child.kill();
            let _ = child.wait();
            cleanup_private_dir(&dir);
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!("write immutable C snapshot to compiler: {error}"),
            )));
        }
        let output = match child.wait_with_output() {
            Ok(output) => output,
            Err(error) => {
                cleanup_private_dir(&dir);
                return Err(BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!("wait for C compiler: {error}"),
                )));
            }
        };
        if !output.status.success() {
            cleanup_private_dir(&dir);
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!(
                    "cc failed for {}: {}",
                    src.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            )));
        }
        let bytes = read_stable_regular_file(&out, true, MAX_C_LIBRARY_BYTES)
            .map_err(|error| BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error)));
        cleanup_private_dir(&dir);
        bytes
    }

    fn load_private_c_bytes(
        &mut self,
        ctx: &Ctx,
        key: &str,
        bytes: &[u8],
        span: Span,
    ) -> Result<Rc<CLib>, BridgeOutcome> {
        if let Some(lib) = self.c_libs.get(key) {
            return Ok(lib.clone());
        }
        let (dir, path) = write_private_artifact(bytes)
            .map_err(|error| BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error)))?;
        let loaded = unsafe { libloading::Library::new(&path) };
        #[cfg(unix)]
        if let Err(error) = remove_private_artifact(&dir, &path) {
            drop(loaded);
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &error,
            )));
        }
        match loaded {
            Ok(lib) => {
                let lib = Rc::new(CLib { lib });
                self.c_libs.insert(key.to_string(), lib.clone());
                Ok(lib)
            }
            Err(error) => Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!("dlopen private artifact: {error}"),
            ))),
        }
    }
}

const MAX_C_LIBRARY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_C_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_C_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CParamType {
    Vector(VectorType),
    F64,
    I64,
}

fn c_signature(def: &FnDef) -> Result<CSignature, String> {
    if def.params.is_empty() {
        return Err("unsupported C ABI shape: expected at least one parameter".into());
    }
    let mut params = Vec::with_capacity(def.params.len());
    for param in &def.params {
        if param.kind != ParamKind::Normal || param.default.is_some() {
            return Err(format!(
                "unsupported C ABI parameter {}: variadic/default parameters are not ABI-stable",
                param.name
            ));
        }
        let ty = param
            .ty
            .as_ref()
            .ok_or_else(|| format!("C ABI parameter {} requires an explicit type", param.name))?;
        params.push(c_param_type(ty).ok_or_else(|| {
            format!(
                "unsupported C ABI parameter type for {}: {}",
                param.name,
                render_type(ty)
            )
        })?);
    }
    let ret = def
        .ret
        .as_ref()
        .ok_or_else(|| "C ABI return requires an explicit type".to_string())?;
    if params
        .iter()
        .all(|param| matches!(param, CParamType::Vector(_)))
    {
        if !(1..=2).contains(&params.len()) {
            return Err(format!(
                "unsupported C ABI shape: {} vector parameters",
                params.len()
            ));
        }
        let ret = match named_leaf(ret) {
            Some("f32") => FloatReturn::F32,
            Some("f64") => FloatReturn::F64,
            _ => {
                return Err(format!(
                    "C vector ABI must return f32 or f64, not {}",
                    render_type(ret)
                ))
            }
        };
        return Ok(CSignature::Vectors {
            params: params
                .into_iter()
                .map(|param| match param {
                    CParamType::Vector(vector) => vector,
                    _ => unreachable!(),
                })
                .collect(),
            ret,
        });
    }
    if params.iter().all(|param| *param == CParamType::F64) {
        if !(1..=3).contains(&params.len()) || named_leaf(ret) != Some("f64") {
            return Err("f64 C ABI supports one to three f64 parameters returning f64".into());
        }
        return Ok(CSignature::F64Scalars(params.len()));
    }
    if params.iter().all(|param| *param == CParamType::I64) {
        if !(1..=3).contains(&params.len()) || !matches!(named_leaf(ret), Some("i64" | "int")) {
            return Err(
                "i64 C ABI supports one to three i64/int parameters returning i64/int".into(),
            );
        }
        return Ok(CSignature::I64Scalars(params.len()));
    }
    Err("unsupported C ABI shape: mixed vector, f64, and i64 parameters are forbidden".into())
}

fn c_param_type(ty: &Type) -> Option<CParamType> {
    let TypeKind::Named { path, args } = &ty.kind else {
        return None;
    };
    match path.last().map(String::as_str) {
        Some("Embedding") if args.is_empty() => Some(CParamType::Vector(VectorType::Embedding)),
        Some("list" | "List") if args.len() == 1 && named_leaf(&args[0]) == Some("f32") => {
            Some(CParamType::Vector(VectorType::ListF32))
        }
        Some("f64") if args.is_empty() => Some(CParamType::F64),
        Some("i64" | "int") if args.is_empty() => Some(CParamType::I64),
        _ => None,
    }
}

fn named_leaf(ty: &Type) -> Option<&str> {
    match &ty.kind {
        TypeKind::Named { path, args } if args.is_empty() => path.last().map(String::as_str),
        _ => None,
    }
}

fn render_type(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Named { path, args } => {
            let mut rendered = path.join(".");
            if !args.is_empty() {
                rendered.push('[');
                rendered.push_str(&args.iter().map(render_type).collect::<Vec<_>>().join(", "));
                rendered.push(']');
            }
            rendered
        }
        TypeKind::Tuple(_) => "tuple".into(),
        TypeKind::Fn { .. } => "function".into(),
        TypeKind::None => "None".into(),
    }
}

fn marshal_c_args(signature: &CSignature, values: &[Value]) -> Result<CArgs, String> {
    let expected = match signature {
        CSignature::Vectors { params, .. } => params.len(),
        CSignature::F64Scalars(count) | CSignature::I64Scalars(count) => *count,
    };
    if values.len() != expected {
        return Err(format!(
            "C ABI expected {expected} arguments, got {}",
            values.len()
        ));
    }
    match signature {
        CSignature::Vectors { params, .. } => {
            let vectors = params
                .iter()
                .zip(values)
                .enumerate()
                .map(|(index, (ty, value))| marshal_f32_vector(*ty, value, index))
                .collect::<Result<Vec<_>, _>>()?;
            let len = vectors[0].len();
            if !vectors.iter().all(|vector| vector.len() == len) {
                return Err("C vector arguments must share one length".into());
            }
            Ok(CArgs::Vectors(vectors))
        }
        CSignature::F64Scalars(_) => values
            .iter()
            .enumerate()
            .map(|(index, value)| match value {
                Value::Float(value) => Ok(*value),
                _ => Err(format!(
                    "C f64 argument {index} requires a runtime f64 value"
                )),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(CArgs::F64),
        CSignature::I64Scalars(_) => values
            .iter()
            .enumerate()
            .map(|(index, value)| match value {
                Value::Int(value) => Ok(*value),
                Value::BigInt(value) => value.to_i64().ok_or_else(|| {
                    format!("C i64 argument {index} is outside the signed 64-bit ABI range")
                }),
                _ => Err(format!(
                    "C i64 argument {index} requires a runtime int value"
                )),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(CArgs::I64),
    }
}

fn marshal_f32_vector(ty: VectorType, value: &Value, index: usize) -> Result<Vec<f32>, String> {
    match (ty, value) {
        (VectorType::Embedding, Value::Embedding(values)) => values
            .iter()
            .enumerate()
            .map(|(item, value)| checked_f32(*value, index, item))
            .collect(),
        (VectorType::Embedding, Value::Tensor(tensor)) if tensor.shape.len() == 1 => tensor
            .data
            .iter()
            .enumerate()
            .map(|(item, value)| checked_f32(*value, index, item))
            .collect(),
        (VectorType::ListF32, Value::List(values)) => values
            .borrow()
            .iter()
            .enumerate()
            .map(|(item, value)| match value {
                Value::Float(value) => checked_f32(*value, index, item),
                Value::Int(value) => {
                    let narrowed = *value as f32;
                    if narrowed.is_finite() {
                        Ok(narrowed)
                    } else {
                        Err(format!(
                            "C vector argument {index} item {item} is not finite f32"
                        ))
                    }
                }
                Value::BigInt(value) => match value.to_f32() {
                    Some(narrowed) if narrowed.is_finite() => Ok(narrowed),
                    _ => Err(format!(
                        "C vector argument {index} item {item} is outside finite f32"
                    )),
                },
                _ => Err(format!(
                    "C vector argument {index} item {item} is not numeric"
                )),
            })
            .collect(),
        (VectorType::Embedding, _) => Err(format!(
            "C vector argument {index} requires an Embedding value"
        )),
        (VectorType::ListF32, _) => Err(format!(
            "C vector argument {index} requires a list[f32] value"
        )),
    }
}

fn checked_f32(value: f64, index: usize, item: usize) -> Result<f32, String> {
    let narrowed = value as f32;
    if value.is_finite() && narrowed.is_finite() {
        Ok(narrowed)
    } else {
        Err(format!(
            "C vector argument {index} item {item} is not finite f32"
        ))
    }
}

fn prepare_c(src: &Path, arch: &str) -> Result<PreparedC, PrepareCError> {
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let identity = std::process::Command::new(&cc)
        .arg("--version")
        .output()
        .map_err(|error| {
            PrepareCError::Unavailable(format!("C compiler ({cc}) unavailable: {error}"))
        })?;
    if !identity.status.success() {
        return Err(PrepareCError::Failed(format!(
            "C compiler identity failed for {cc}: {}",
            String::from_utf8_lossy(&identity.stderr).trim()
        )));
    }
    let source =
        read_stable_regular_file(src, false, MAX_C_SOURCE_BYTES).map_err(PrepareCError::Failed)?;
    let mut command = std::process::Command::new(&cc);
    command.arg("-E").arg("-P").arg("-x").arg("c");
    add_target_args(&mut command, arch, false);
    if let Some(parent) = src.parent() {
        command.arg("-I").arg(parent);
    }
    let mut child = command
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            PrepareCError::Unavailable(format!("C compiler ({cc}) unavailable: {error}"))
        })?;
    let write_result = child
        .stdin
        .take()
        .ok_or_else(|| "C preprocessor stdin unavailable".to_string())
        .and_then(|mut stdin| {
            stdin
                .write_all(&source)
                .map_err(|error| format!("write C source snapshot: {error}"))
        });
    if let Err(error) = write_result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(PrepareCError::Failed(error));
    }
    let output = child
        .wait_with_output()
        .map_err(|error| PrepareCError::Failed(format!("wait for C preprocessor: {error}")))?;
    if !output.status.success() {
        return Err(PrepareCError::Failed(format!(
            "C preprocessing failed for {}: {}",
            src.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if output.stdout.len() > MAX_C_SNAPSHOT_BYTES {
        return Err(PrepareCError::Failed(format!(
            "C preprocessed snapshot exceeds {MAX_C_SNAPSHOT_BYTES} bytes"
        )));
    }
    let mut compiler_identity = identity.stdout;
    compiler_identity.extend(identity.stderr);
    Ok(PreparedC {
        cc,
        compiler_identity,
        snapshot: output.stdout,
    })
}

fn add_target_args(command: &mut std::process::Command, arch: &str, linking: bool) {
    #[cfg(target_os = "macos")]
    {
        let arch = if arch == "aarch64" { "arm64" } else { arch };
        if linking {
            command.arg("-dynamiclib");
        }
        command.arg("-arch").arg(arch);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (command, arch, linking);
}

fn native_build_key(root: &Path, src: &Path, arch: &str, prepared: &PreparedC) -> String {
    let relative = src.strip_prefix(root).unwrap_or(src);
    let mut hasher = Sha256::new();
    hasher.update(b"sema-cabi-v4-private\0-O2\0-fPIC\0-shared\0");
    hasher.update(std::env::consts::OS.as_bytes());
    hasher.update(arch.as_bytes());
    hasher.update(relative.to_string_lossy().as_bytes());
    hasher.update(&prepared.compiler_identity);
    hasher.update(&prepared.snapshot);
    format!("source:{:x}", hasher.finalize())
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn read_verified_sha256(path: &Path, want: &str) -> Result<Vec<u8>, String> {
    let want = want.trim().trim_start_matches("sha256:");
    if want.len() != 64 || !want.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("prebuilt C library sha256 must contain exactly 64 hex digits".into());
    }
    let bytes = read_stable_regular_file(path, false, MAX_C_LIBRARY_BYTES)?;
    let got = sha256(&bytes);
    if got.eq_ignore_ascii_case(want) {
        Ok(bytes)
    } else {
        Err(format!(
            "sha256 mismatch for {}: expected {want}, got {got}",
            path.display()
        ))
    }
}

fn private_artifact_dir() -> Result<PathBuf, String> {
    let base = std::env::temp_dir();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for attempt in 0..128_u64 {
        let nonce = NEXT_NATIVE_BUILD.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!(
            "sema-cabi-{}-{nanos:x}-{nonce:x}-{attempt:x}",
            std::process::id()
        ));
        match create_private_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("create private C artifact directory: {error}")),
        }
    }
    Err("cannot allocate a unique private C artifact directory".into())
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

fn write_private_artifact(bytes: &[u8]) -> Result<(PathBuf, PathBuf), String> {
    let dir = private_artifact_dir()?;
    let path = dir.join(format!("library.{DYLIB_EXT}"));
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| format!("create private C artifact: {error}"))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| format!("write private C artifact: {error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o500))
                .map_err(|error| format!("seal private C artifact: {error}"))?;
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|error| format!("verify private C artifact: {error}"))?;
        let mut written = Vec::with_capacity(bytes.len());
        file.read_to_end(&mut written)
            .map_err(|error| format!("verify private C artifact: {error}"))?;
        if written != bytes {
            return Err("private C artifact changed before load".into());
        }
        verify_open_path(&file, &path, true)?;
        Ok(())
    })();
    if let Err(error) = result {
        cleanup_private_dir(&dir);
        return Err(error);
    }
    Ok((dir, path))
}

fn read_stable_regular_file(
    path: &Path,
    single_link: bool,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    verify_open_path(&file, path, single_link)?;
    let len = file
        .metadata()
        .map_err(|error| format!("stat {}: {error}", path.display()))?
        .len();
    if len == 0 || len > max_bytes {
        return Err(format!("{} must be 1..={max_bytes} bytes", path.display()));
    }
    let mut file = file;
    let mut first = Vec::with_capacity(len as usize);
    file.read_to_end(&mut first)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("rewind {}: {error}", path.display()))?;
    let mut second = Vec::with_capacity(first.len());
    file.read_to_end(&mut second)
        .map_err(|error| format!("reread {}: {error}", path.display()))?;
    if first != second {
        return Err(format!("{} changed while being read", path.display()));
    }
    verify_open_path(&file, path, single_link)?;
    Ok(first)
}

fn verify_open_path(file: &File, path: &Path, single_link: bool) -> Result<(), String> {
    let file_meta = file
        .metadata()
        .map_err(|error| format!("stat open {}: {error}", path.display()))?;
    let path_meta = std::fs::symlink_metadata(path)
        .map_err(|error| format!("lstat {}: {error}", path.display()))?;
    if !file_meta.is_file()
        || !path_meta.file_type().is_file()
        || !same_file(&file_meta, &path_meta)
    {
        return Err(format!("{} is not the opened regular file", path.display()));
    }
    #[cfg(unix)]
    if single_link {
        use std::os::unix::fs::MetadataExt;
        if file_meta.nlink() != 1 {
            return Err(format!("{} has unexpected hard links", path.display()));
        }
    }
    #[cfg(not(unix))]
    let _ = single_link;
    Ok(())
}

#[cfg(unix)]
fn same_file(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(unix))]
fn same_file(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    left.len() == right.len()
}

#[cfg(unix)]
fn remove_private_artifact(dir: &Path, path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|error| format!("unlink private C artifact: {error}"))?;
    std::fs::remove_dir(dir)
        .map_err(|error| format!("remove private C artifact directory: {error}"))
}

fn cleanup_private_dir(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_memory_key_separates_architectures_source_and_compiler() {
        let root = std::env::temp_dir().join(format!("sema-cabi-cache-{}", std::process::id()));
        let src = root.join("kernel.c");
        std::fs::create_dir_all(&root).unwrap();
        let mut prepared = PreparedC {
            cc: "cc".into(),
            compiler_identity: b"compiler-a".to_vec(),
            snapshot: b"double f(void) { return 1.0; }".to_vec(),
        };
        let x86 = native_build_key(&root, &src, "x86_64", &prepared);
        let arm = native_build_key(&root, &src, "aarch64", &prepared);
        assert_ne!(x86, arm);
        prepared.snapshot = b"double f(void) { return 2.0; }".to_vec();
        assert_ne!(x86, native_build_key(&root, &src, "x86_64", &prepared));
        prepared.compiler_identity = b"compiler-b".to_vec();
        assert_ne!(x86, native_build_key(&root, &src, "x86_64", &prepared));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preprocessing_tracks_local_header_content() {
        let root = std::env::temp_dir().join(format!("sema-cabi-header-{}", std::process::id()));
        let src = root.join("kernel.c");
        let header = root.join("kernel.h");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            &src,
            "#include \"kernel.h\"\ndouble f(void) { return VALUE; }",
        )
        .unwrap();
        std::fs::write(&header, "#define VALUE 1.0").unwrap();
        let Ok(first) = prepare_c(&src, std::env::consts::ARCH) else {
            let _ = std::fs::remove_dir_all(root);
            return;
        };
        let first_key = native_build_key(&root, &src, std::env::consts::ARCH, &first);
        std::fs::write(&header, "#define VALUE 2.0").unwrap();
        let second = prepare_c(&src, std::env::consts::ARCH).unwrap();
        let second_key = native_build_key(&root, &src, std::env::consts::ARCH, &second);
        assert_ne!(first_key, second_key);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_artifacts_are_unique_and_content_verified() {
        use std::os::unix::fs::PermissionsExt;

        let bytes = b"not-a-real-library";
        let (first_dir, first) = write_private_artifact(bytes).unwrap();
        let (second_dir, second) = write_private_artifact(bytes).unwrap();
        assert_ne!(first_dir, second_dir);
        assert_eq!(
            std::fs::metadata(&first_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            read_stable_regular_file(&first, true, MAX_C_LIBRARY_BYTES).unwrap(),
            bytes
        );
        remove_private_artifact(&first_dir, &first).unwrap();
        remove_private_artifact(&second_dir, &second).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn verified_prebuilt_rejects_symlink_and_wrong_digest() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("sema-cabi-prebuilt-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let real = root.join(format!("real.{DYLIB_EXT}"));
        let link = root.join(format!("link.{DYLIB_EXT}"));
        std::fs::write(&real, b"library-bytes").unwrap();
        symlink(&real, &link).unwrap();
        assert!(read_verified_sha256(&link, &sha256(b"library-bytes"))
            .unwrap_err()
            .contains("not the opened regular file"));
        assert!(read_verified_sha256(&real, &sha256(b"wrong"))
            .unwrap_err()
            .contains("sha256 mismatch"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Call `symbol` through the exact trampoline selected from the `FnDef`.
/// `unsafe`: C does not carry symbol type metadata, so the bridge declaration
/// remains the authority for the foreign symbol's actual ABI.
unsafe fn call_c_symbol(
    lib: &libloading::Library,
    symbol: &[u8],
    signature: &CSignature,
    args: &CArgs,
) -> Result<Value, String> {
    match (signature, args) {
        (CSignature::Vectors { params, ret }, CArgs::Vectors(vecs)) => {
            let len = vecs[0].len();
            match (params.len(), ret) {
                (2, FloatReturn::F32) => {
                    let f: libloading::Symbol<
                        unsafe extern "C" fn(*const f32, *const f32, usize) -> f32,
                    > = lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                    Ok(Value::Float(
                        f(vecs[0].as_ptr(), vecs[1].as_ptr(), len) as f64
                    ))
                }
                (2, FloatReturn::F64) => {
                    let f: libloading::Symbol<
                        unsafe extern "C" fn(*const f32, *const f32, usize) -> f64,
                    > = lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                    Ok(Value::Float(f(vecs[0].as_ptr(), vecs[1].as_ptr(), len)))
                }
                (1, FloatReturn::F32) => {
                    let f: libloading::Symbol<unsafe extern "C" fn(*const f32, usize) -> f32> =
                        lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                    Ok(Value::Float(f(vecs[0].as_ptr(), len) as f64))
                }
                (1, FloatReturn::F64) => {
                    let f: libloading::Symbol<unsafe extern "C" fn(*const f32, usize) -> f64> =
                        lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                    Ok(Value::Float(f(vecs[0].as_ptr(), len)))
                }
                _ => Err("internal C vector ABI dispatch mismatch".into()),
            }
        }
        (CSignature::F64Scalars(count), CArgs::F64(values)) => match count {
            1 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64) -> f64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Float(f(values[0])))
            }
            2 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64, f64) -> f64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Float(f(values[0], values[1])))
            }
            3 => {
                let f: libloading::Symbol<unsafe extern "C" fn(f64, f64, f64) -> f64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Float(f(values[0], values[1], values[2])))
            }
            _ => Err("internal C f64 ABI dispatch mismatch".into()),
        },
        (CSignature::I64Scalars(count), CArgs::I64(values)) => match count {
            1 => {
                let f: libloading::Symbol<unsafe extern "C" fn(i64) -> i64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Int(f(values[0])))
            }
            2 => {
                let f: libloading::Symbol<unsafe extern "C" fn(i64, i64) -> i64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Int(f(values[0], values[1])))
            }
            3 => {
                let f: libloading::Symbol<unsafe extern "C" fn(i64, i64, i64) -> i64> =
                    lib.get(symbol).map_err(|e| format!("symbol: {e}"))?;
                Ok(Value::Int(f(values[0], values[1], values[2])))
            }
            _ => Err("internal C i64 ABI dispatch mismatch".into()),
        },
        _ => Err("internal C ABI signature/argument mismatch".into()),
    }
}
