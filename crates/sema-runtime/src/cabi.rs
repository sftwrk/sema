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

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use num_traits::ToPrimitive;
use sha2::{Digest, Sha256};

use sema_core::ast::{FnDef, ParamKind, Type, TypeKind};
use sema_core::span::Span;

use crate::interop::{BridgeOutcome, BridgeTarget};
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{
    run_bounded_preconfigured, ChildError, ChildErrorKind, CommandLimits,
};
use crate::value::Value;

/// A loaded C shared library. The `libloading::Library` is kept alive for the
/// interpreter's lifetime so returned symbols stay valid.
pub struct CLib {
    lib: libloading::Library,
    artifact_identity: Option<CArtifactIdentity>,
}

#[derive(Clone)]
struct CArtifactIdentity {
    translation_sha256: String,
    artifact_sha256: String,
}

#[derive(Clone, Debug)]
pub(crate) struct CCompilerIdentity {
    pub path: String,
    pub sha256: String,
    pub linker_path: Option<String>,
    pub linker_sha256: Option<String>,
    pub sysroot_path: Option<String>,
    pub sysroot_settings_sha256: Option<String>,
    pub toolchain_manifest_sha256: Option<String>,
}

#[derive(Clone)]
struct CachedNativeIdentity {
    metadata: std::fs::Metadata,
    sha256: String,
    header: Vec<u8>,
}

#[cfg(target_os = "macos")]
const DYLIB_EXT: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const DYLIB_EXT: &str = "so";
#[cfg(windows)]
const DYLIB_EXT: &str = "dll";
static NEXT_NATIVE_BUILD: AtomicU64 = AtomicU64::new(0);
static NATIVE_IDENTITY_CACHE: OnceLock<Mutex<BTreeMap<PathBuf, CachedNativeIdentity>>> =
    OnceLock::new();

struct PreparedC {
    compiler: CCompilerIdentity,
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

pub(crate) fn validate_c_symbol(symbol: &str) -> Result<(), String> {
    let mut bytes = symbol.bytes();
    let Some(first) = bytes.next() else {
        return Err("C ABI symbol must not be empty".into());
    };
    if symbol.len() > 256
        || !(first.is_ascii_alphabetic() || first == b'_')
        || !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err("C ABI symbol must be a bounded ASCII C identifier (maximum 256 bytes)".into());
    }
    Ok(())
}

pub(crate) fn c_signature_identity(def: &FnDef) -> Result<String, String> {
    c_signature(def).map(|signature| format!("{signature:?}"))
}

pub(crate) fn validate_c_call(def: &FnDef, params: &[Value]) -> Result<(), String> {
    let signature = c_signature(def)?;
    marshal_c_args(&signature, params).map(|_| ())
}

pub(crate) fn require_qualified_c_abi_platform(source_kind: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") || (cfg!(unix) && source_kind == "c-prebuilt") {
        Ok(())
    } else if cfg!(windows) {
        Err(
            "C ABI execution is disabled on Windows until loader dependency search, private ACLs, cleanup, and native toolchain identities are approval-bound"
                .into(),
        )
    } else if source_kind == "c-source" {
        Err(
            "C source compilation is only qualified on macOS; non-macOS source compilation is disabled until the complete compiler, linker, assembler, resource, specs, and sysroot closure is approval-bound"
                .into(),
        )
    } else {
        Err(
            "C ABI execution is unavailable on this platform until its loader and native toolchain are qualified"
                .into(),
        )
    }
}

pub(crate) fn resolve_c_compiler() -> Result<CCompilerIdentity, String> {
    require_qualified_c_abi_platform("c-source")?;
    let requested = std::env::var("CC").unwrap_or_else(|_| default_c_compiler().to_string());
    c_compiler_identity(&requested)
}

#[cfg(target_os = "macos")]
fn default_c_compiler() -> &'static str {
    "/Library/Developer/CommandLineTools/usr/bin/clang"
}

#[cfg(not(target_os = "macos"))]
fn default_c_compiler() -> &'static str {
    "cc"
}

fn c_compiler_identity(requested: &str) -> Result<CCompilerIdentity, String> {
    if requested.is_empty() || requested.len() > 4096 {
        return Err("C compiler name must contain 1..=4096 bytes".into());
    }
    let requested_path = Path::new(&requested);
    let candidate = if requested_path.is_absolute() {
        requested_path.to_path_buf()
    } else {
        if requested_path.components().count() != 1 {
            return Err("relative C compiler paths are not supported; use an absolute path".into());
        }
        let path = std::env::var_os("PATH")
            .ok_or_else(|| "PATH is unavailable while resolving the C compiler".to_string())?;
        std::env::split_paths(&path)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(requested))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| format!("C compiler ({requested}) is unavailable"))?
    };
    let resolved = candidate
        .canonicalize()
        .map_err(|error| format!("resolve C compiler {}: {error}", candidate.display()))?;
    #[cfg(target_os = "macos")]
    let resolved = resolve_macos_compiler_driver(resolved)?;
    let path = resolved
        .to_str()
        .ok_or_else(|| "resolved C compiler path is not valid UTF-8".to_string())?;
    if path.len() > 4096 {
        return Err("resolved C compiler path exceeds 4096 bytes".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if resolved
            .metadata()
            .map_err(|error| format!("inspect C compiler {path}: {error}"))?
            .permissions()
            .mode()
            & 0o111
            == 0
        {
            return Err(format!("C compiler {path} is not executable"));
        }
    }
    let (digest, header) = read_native_identity_for_approval(&resolved, MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&header) {
        return Err("C compiler must be a native executable, not a script or wrapper".into());
    }
    let identity = CCompilerIdentity {
        path: path.to_string(),
        sha256: digest,
        linker_path: None,
        linker_sha256: None,
        sysroot_path: None,
        sysroot_settings_sha256: None,
        toolchain_manifest_sha256: None,
    };
    #[cfg(target_os = "macos")]
    let identity = {
        let mut identity = identity;
        populate_macos_toolchain_identity(&mut identity)?;
        identity
    };
    Ok(identity)
}

fn verify_c_compiler(identity: &CCompilerIdentity) -> Result<(), String> {
    let (digest, header) =
        read_cached_immutable_identity(Path::new(&identity.path), MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&header) {
        return Err("C compiler changed into a non-native executable after approval".into());
    }
    if digest == identity.sha256 {
        Ok(())
    } else {
        Err(format!(
            "C compiler identity changed after approval: expected {}, got {digest}",
            identity.sha256
        ))
    }
}

#[cfg(target_os = "macos")]
fn resolve_macos_compiler_driver(resolved: PathBuf) -> Result<PathBuf, String> {
    let system_launcher = matches!(
        resolved.to_str(),
        Some("/usr/bin/cc" | "/usr/bin/clang" | "/usr/bin/gcc")
    );
    if !system_launcher {
        return Ok(resolved);
    }
    Err(format!(
        "macOS C source bridges reject the xcrun launcher {}; set CC to the direct, immutable compiler (for example /Library/Developer/CommandLineTools/usr/bin/clang)",
        resolved.display()
    ))
}

#[cfg(target_os = "macos")]
fn populate_macos_toolchain_identity(identity: &mut CCompilerIdentity) -> Result<(), String> {
    const ROOT: &str = "/Library/Developer/CommandLineTools";
    let direct_driver = format!("{ROOT}/usr/bin/clang");
    if identity.path != direct_driver {
        return Ok(());
    }
    let linker = Path::new(ROOT)
        .join("usr/bin/ld")
        .canonicalize()
        .map_err(|error| format!("resolve macOS C linker under {ROOT}: {error}"))?;
    let sysroot = Path::new(ROOT)
        .join("SDKs/MacOSX.sdk")
        .canonicalize()
        .map_err(|error| format!("resolve macOS C SDK under {ROOT}: {error}"))?;
    let settings = sysroot.join("SDKSettings.json");
    verify_immutable_root_path(&linker, "macOS C linker")?;
    let (linker_sha256, linker_header) =
        read_cached_immutable_identity(&linker, MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&linker_header) {
        return Err(format!(
            "macOS C linker {} is not a native executable",
            linker.display()
        ));
    }
    let settings_bytes = read_stable_regular_file(&settings, false, MAX_C_SDK_SETTINGS_BYTES)?;
    identity.linker_path = Some(path_string(&linker, "macOS C linker")?);
    identity.linker_sha256 = Some(linker_sha256);
    identity.sysroot_path = Some(path_string(&sysroot, "macOS C SDK")?);
    identity.sysroot_settings_sha256 = Some(sha256(&settings_bytes));
    identity.toolchain_manifest_sha256 = Some(macos_toolchain_manifest(identity)?);
    Ok(())
}

#[cfg(target_os = "macos")]
fn path_string(path: &Path, label: &str) -> Result<String, String> {
    let value = path
        .to_str()
        .ok_or_else(|| format!("{label} path is not valid UTF-8"))?;
    if value.len() > 4096 {
        return Err(format!("{label} path exceeds 4096 bytes"));
    }
    Ok(value.to_string())
}

#[cfg(unix)]
fn verify_immutable_c_compiler_path(identity: &CCompilerIdentity) -> Result<(), String> {
    verify_immutable_root_path(Path::new(&identity.path), "C compiler")?;
    verify_c_compiler(identity)?;
    #[cfg(target_os = "macos")]
    verify_macos_toolchain(identity)?;
    Ok(())
}

#[cfg(unix)]
fn verify_immutable_root_path(path: &Path, label: &str) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor)
            .map_err(|error| format!("inspect {label} path {}: {error}", ancestor.display()))?;
        if metadata.file_type().is_symlink() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0
        {
            return Err(format!(
                "{label} path {} must be root-owned and not group/world writable",
                ancestor.display()
            ));
        }
        if unsafe {
            let path = std::ffi::CString::new(ancestor.as_os_str().as_bytes())
                .map_err(|_| format!("{label} path contains NUL"))?;
            libc::geteuid() != 0 && libc::access(path.as_ptr(), libc::W_OK) == 0
        } {
            return Err(format!(
                "{label} path {} is writable by the runtime user",
                ancestor.display()
            ));
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_macos_toolchain(identity: &CCompilerIdentity) -> Result<(), String> {
    let (Some(linker_path), Some(linker_sha256), Some(sysroot_path), Some(settings_sha256)) = (
        identity.linker_path.as_deref(),
        identity.linker_sha256.as_deref(),
        identity.sysroot_path.as_deref(),
        identity.sysroot_settings_sha256.as_deref(),
    ) else {
        return Err("macOS C source compilation requires approval-bound direct compiler, linker, and SDK identities".into());
    };
    let linker = Path::new(linker_path);
    verify_immutable_root_path(linker, "C linker")?;
    let (digest, header) = read_cached_immutable_identity(linker, MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&header) || digest != linker_sha256 {
        return Err("macOS C linker identity changed after approval".into());
    }
    let sysroot = Path::new(sysroot_path);
    verify_immutable_root_path(sysroot, "C SDK")?;
    if !sysroot.is_dir() {
        return Err(format!("C SDK {} is not a directory", sysroot.display()));
    }
    let settings = sysroot.join("SDKSettings.json");
    verify_immutable_root_path(&settings, "C SDK settings")?;
    let bytes = read_stable_regular_file(&settings, false, MAX_C_SDK_SETTINGS_BYTES)?;
    if sha256(&bytes) != settings_sha256 {
        return Err("macOS C SDK settings identity changed after approval".into());
    }
    let expected_manifest = identity
        .toolchain_manifest_sha256
        .as_deref()
        .ok_or_else(|| {
            "macOS C source compilation requires an approval-bound toolchain manifest".to_string()
        })?;
    if macos_toolchain_manifest(identity)? != expected_manifest {
        return Err("macOS C toolchain manifest changed after approval".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_toolchain_manifest(identity: &CCompilerIdentity) -> Result<String, String> {
    const ROOT: &str = "/Library/Developer/CommandLineTools";
    let mut entries = vec![
        ("driver".to_string(), identity.sha256.clone()),
        (
            "linker".to_string(),
            identity
                .linker_sha256
                .clone()
                .ok_or_else(|| "macOS C linker digest is missing".to_string())?,
        ),
        (
            "sdk-settings".to_string(),
            identity
                .sysroot_settings_sha256
                .clone()
                .ok_or_else(|| "macOS C SDK settings digest is missing".to_string())?,
        ),
    ];
    let lto = Path::new(ROOT).join("usr/lib/libLTO.dylib");
    verify_immutable_root_path(&lto, "macOS C libLTO")?;
    let (lto_digest, lto_header) = read_cached_immutable_identity(&lto, MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&lto_header) {
        return Err("macOS C libLTO is not a native library".into());
    }
    entries.push(("usr/lib/libLTO.dylib".into(), lto_digest));
    collect_toolchain_manifest_entries(
        Path::new(ROOT),
        &Path::new(ROOT).join("usr/lib/clang"),
        &mut entries,
    )?;
    entries.sort();
    let mut hasher = Sha256::new();
    hasher.update(b"sema-macos-c-toolchain-v1\0");
    for (path, digest) in entries {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(digest.as_bytes());
        hasher.update(b"\0");
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(target_os = "macos")]
fn collect_toolchain_manifest_entries(
    root: &Path,
    resource_dir: &Path,
    entries: &mut Vec<(String, String)>,
) -> Result<(), String> {
    let mut pending = vec![(resource_dir.to_path_buf(), 0_u8)];
    let mut files = 0_usize;
    let mut total_bytes = 0_u64;
    while let Some((directory, depth)) = pending.pop() {
        if depth > MAX_C_TOOLCHAIN_DEPTH {
            return Err("macOS C resource directory exceeds the manifest depth limit".into());
        }
        verify_immutable_root_path(&directory, "macOS C resource directory")?;
        let mut children = std::fs::read_dir(&directory)
            .map_err(|error| format!("read C resource directory {}: {error}", directory.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("read C resource entry: {error}"))?;
        children.sort_by_key(std::fs::DirEntry::path);
        for child in children {
            files += 1;
            if files > MAX_C_TOOLCHAIN_FILES {
                return Err("macOS C toolchain manifest exceeds the file-count limit".into());
            }
            let path = child.path();
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|error| format!("inspect C resource {}: {error}", path.display()))?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| "C resource escaped the toolchain root".to_string())?
                .to_string_lossy()
                .into_owned();
            if metadata.file_type().is_symlink() {
                verify_immutable_root_path(
                    path.parent().expect("resource entry has a parent"),
                    "macOS C resource parent",
                )?;
                let target = std::fs::read_link(&path)
                    .map_err(|error| format!("read C resource link {}: {error}", path.display()))?;
                entries.push((
                    format!("link:{relative}"),
                    sha256(target.as_os_str().as_encoded_bytes()),
                ));
            } else if metadata.is_dir() {
                pending.push((path, depth + 1));
            } else if metadata.is_file() {
                total_bytes = total_bytes
                    .checked_add(metadata.len())
                    .ok_or_else(|| "macOS C toolchain manifest size overflow".to_string())?;
                if total_bytes > MAX_C_TOOLCHAIN_BYTES {
                    return Err("macOS C toolchain manifest exceeds the byte limit".into());
                }
                verify_immutable_root_path(&path, "macOS C resource")?;
                let (digest, _) = read_cached_immutable_identity(&path, MAX_C_COMPILER_BYTES)?;
                entries.push((relative, digest));
            } else {
                return Err(format!("unsupported C resource entry {}", path.display()));
            }
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn verify_immutable_c_compiler_path(_identity: &CCompilerIdentity) -> Result<(), String> {
    Err("C source compilation requires an immutable compiler-path verifier on this platform".into())
}

fn is_native_executable(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some(
            b"\x7fELF"
                | b"\xFE\xED\xFA\xCE"
                | b"\xCE\xFA\xED\xFE"
                | b"\xFE\xED\xFA\xCF"
                | b"\xCF\xFA\xED\xFE"
                | b"\xCA\xFE\xBA\xBE"
                | b"\xBE\xBA\xFE\xCA"
                | b"\xCA\xFE\xBA\xBF"
                | b"\xBF\xBA\xFE\xCA"
        )
    ) || bytes.starts_with(b"MZ")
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
        let lib = match self.resolve_c_lib(ctx, target, name, def, span) {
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
        name: &str,
        def: &FnDef,
        span: Span,
    ) -> Result<Rc<CLib>, BridgeOutcome> {
        let Some(source) = &target.source else {
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!("c bridge {} has no immutable C source", target.cache_id),
            )));
        };
        if let Err(error) = require_qualified_c_abi_platform(&source.kind) {
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiPlatformError",
                &error,
            )));
        }
        if source.kind == "c-prebuilt" {
            let key = format!("prebuilt:{}", source.sha256);
            return self.load_private_c_bytes(ctx, &key, &source.bytes, None, span);
        }
        if source.kind != "c-source" {
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &format!("unsupported immutable C artifact kind {}", source.kind),
            )));
        }
        let Some(compiler) = &target.compiler else {
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                "C source bridge has no approval-bound compiler identity",
            )));
        };
        let src = self.root.join(&source.logical_path);
        let key = native_admission_key(&source.sha256, std::env::consts::ARCH, compiler);
        let effect_scope = target
            .effect_scope(name)
            .expect("c bridge target has a live family");
        if let Some(lib) = self.c_libs.get(&key).cloned() {
            if let Some(identity) = &lib.artifact_identity {
                let resource = target
                    .c_execution_resource(
                        name,
                        def,
                        &identity.translation_sha256,
                        &identity.artifact_sha256,
                    )
                    .map_err(|error| {
                        BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error))
                    })?;
                self.check_effect_op_scoped_resource(
                    ctx,
                    span,
                    "ffi.call",
                    &effect_scope,
                    &resource,
                )
                .map_err(BridgeOutcome::Error)?;
            }
            return Ok(lib);
        }
        let mut prepared = match prepare_c(&source.bytes, &src, std::env::consts::ARCH, compiler) {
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
        let translation_sha256 = sha256(&prepared.snapshot);
        let bytes = self.compile_c(ctx, &src, &mut prepared, span)?;
        let artifact_identity = CArtifactIdentity {
            translation_sha256,
            artifact_sha256: sha256(&bytes),
        };
        let execution_resource = target
            .c_execution_resource(
                name,
                def,
                &artifact_identity.translation_sha256,
                &artifact_identity.artifact_sha256,
            )
            .map_err(|error| BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error)))?;
        self.journal.record(
            "bridge.c.execute",
            &[("resource", execution_resource.clone())],
        );
        self.check_effect_op_scoped_resource(
            ctx,
            span,
            "ffi.call",
            &effect_scope,
            &execution_resource,
        )
        .map_err(BridgeOutcome::Error)?;
        self.load_private_c_bytes(ctx, &key, &bytes, Some(artifact_identity), span)
    }

    fn compile_c(
        &mut self,
        ctx: &Ctx,
        src: &Path,
        prepared: &mut PreparedC,
        span: Span,
    ) -> Result<Vec<u8>, BridgeOutcome> {
        let dir = private_artifact_dir()
            .map_err(|error| BridgeOutcome::Error(self.flow_err(ctx, span, "CAbiError", &error)))?;
        let out = dir.join(format!("compiler-output.{DYLIB_EXT}"));
        if let Err(error) = verify_immutable_c_compiler_path(&prepared.compiler) {
            cleanup_private_dir(&dir);
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &error,
            )));
        }
        let mut cmd = std::process::Command::new(&prepared.compiler.path);
        cmd.arg("-x")
            .arg("c")
            .arg("-O2")
            .arg("-fPIC")
            .arg("-shared");
        add_target_args(&mut cmd, std::env::consts::ARCH, true);
        add_toolchain_args(&mut cmd, &prepared.compiler, true);
        cmd.arg("-o").arg(&out).arg("-");
        configure_c_command(&mut cmd, &dir);
        self.journal.record(
            "bridge.compile",
            &[
                ("cc", prepared.compiler.path.clone()),
                ("cc_sha256", prepared.compiler.sha256.clone()),
                ("src", src.display().to_string()),
            ],
        );
        let output = match run_bounded_preconfigured(
            &mut cmd,
            "C compiler",
            C_COMPILE_LIMITS,
            Some(std::mem::take(&mut prepared.snapshot)),
            Some(C_COMPILER_MEMORY_BYTES),
        ) {
            Ok(output) => output,
            Err(error) => {
                cleanup_private_dir(&dir);
                if error.kind == ChildErrorKind::Spawn {
                    return Err(BridgeOutcome::Unavailable(format!(
                        "C compiler ({}) unavailable: {error}",
                        prepared.compiler.path
                    )));
                }
                return Err(BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "CAbiError",
                    &format!("bounded C compiler failed: {error}"),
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
        if let Err(error) = verify_immutable_c_compiler_path(&prepared.compiler) {
            cleanup_private_dir(&dir);
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                &error,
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
        artifact_identity: Option<CArtifactIdentity>,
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
                let lib = Rc::new(CLib {
                    lib,
                    artifact_identity,
                });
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
const MAX_C_COMPILER_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(target_os = "macos")]
const MAX_C_SDK_SETTINGS_BYTES: u64 = 1024 * 1024;
#[cfg(target_os = "macos")]
const MAX_C_TOOLCHAIN_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(target_os = "macos")]
const MAX_C_TOOLCHAIN_FILES: usize = 4096;
#[cfg(target_os = "macos")]
const MAX_C_TOOLCHAIN_DEPTH: u8 = 16;
const MAX_NATIVE_IDENTITY_CACHE_ENTRIES: usize = 2048;
const MAX_C_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;
const C_COMPILER_MEMORY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const C_IDENTITY_LIMITS: CommandLimits = CommandLimits {
    stdout_bytes: 64 * 1024,
    stderr_bytes: 64 * 1024,
    timeout: std::time::Duration::from_secs(5),
};
const C_PREPROCESS_LIMITS: CommandLimits = CommandLimits {
    stdout_bytes: MAX_C_SNAPSHOT_BYTES,
    stderr_bytes: 1024 * 1024,
    timeout: std::time::Duration::from_secs(30),
};
const C_COMPILE_LIMITS: CommandLimits = CommandLimits {
    stdout_bytes: 1024 * 1024,
    stderr_bytes: 1024 * 1024,
    timeout: std::time::Duration::from_secs(30),
};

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
        TypeKind::Union(items) => items
            .iter()
            .map(render_type)
            .collect::<Vec<_>>()
            .join(" | "),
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
            .f64s()
            .ok_or_else(|| format!("C argument {index} requires an f64 tensor"))?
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

fn prepare_c(
    source: &[u8],
    src: &Path,
    arch: &str,
    compiler: &CCompilerIdentity,
) -> Result<PreparedC, PrepareCError> {
    let scratch = private_artifact_dir().map_err(PrepareCError::Failed)?;
    let result = prepare_c_in(source, src, arch, compiler, &scratch);
    cleanup_private_dir(&scratch);
    result
}

fn prepare_c_in(
    source: &[u8],
    src: &Path,
    arch: &str,
    compiler: &CCompilerIdentity,
    scratch: &Path,
) -> Result<PreparedC, PrepareCError> {
    verify_immutable_c_compiler_path(compiler).map_err(PrepareCError::Failed)?;
    let mut identity_command = std::process::Command::new(&compiler.path);
    identity_command.arg("--version");
    configure_c_command(&mut identity_command, scratch);
    let identity = run_bounded_preconfigured(
        &mut identity_command,
        "C compiler identity",
        C_IDENTITY_LIMITS,
        None,
        Some(C_COMPILER_MEMORY_BYTES),
    )
    .map_err(|error| compiler_process_error(compiler, "identity", error))?;
    if !identity.status.success() {
        return Err(PrepareCError::Failed(format!(
            "C compiler identity failed for {}: {}",
            compiler.path,
            String::from_utf8_lossy(&identity.stderr).trim()
        )));
    }
    verify_immutable_c_compiler_path(compiler).map_err(PrepareCError::Failed)?;
    let mut command = std::process::Command::new(&compiler.path);
    command.arg("-E").arg("-P").arg("-x").arg("c");
    add_target_args(&mut command, arch, false);
    add_toolchain_args(&mut command, compiler, false);
    command.arg("-");
    configure_c_command(&mut command, scratch);
    let output = run_bounded_preconfigured(
        &mut command,
        "C preprocessor",
        C_PREPROCESS_LIMITS,
        Some(source.to_vec()),
        Some(C_COMPILER_MEMORY_BYTES),
    )
    .map_err(|error| compiler_process_error(compiler, "preprocessor", error))?;
    if !output.status.success() {
        return Err(PrepareCError::Failed(format!(
            "C preprocessing failed for {}: {}",
            src.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    verify_immutable_c_compiler_path(compiler).map_err(PrepareCError::Failed)?;
    if output.stdout.len() > MAX_C_SNAPSHOT_BYTES {
        return Err(PrepareCError::Failed(format!(
            "C preprocessed snapshot exceeds {MAX_C_SNAPSHOT_BYTES} bytes"
        )));
    }
    Ok(PreparedC {
        compiler: compiler.clone(),
        snapshot: output.stdout,
    })
}

fn compiler_process_error(
    compiler: &CCompilerIdentity,
    stage: &str,
    error: ChildError,
) -> PrepareCError {
    let message = format!("C compiler {stage} failed for {}: {error}", compiler.path);
    if error.kind == ChildErrorKind::Spawn {
        PrepareCError::Unavailable(message)
    } else {
        PrepareCError::Failed(message)
    }
}

#[cfg(unix)]
fn configure_c_command(command: &mut std::process::Command, scratch: &Path) {
    use std::os::unix::process::CommandExt;

    command
        .env_clear()
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("PATH", "/usr/bin:/bin")
        .env("TEMP", scratch)
        .env("TMP", scratch)
        .env("TMPDIR", scratch);
    // SAFETY: only async-signal-safe setpgid/getrlimit/setrlimit calls run after fork.
    unsafe {
        command.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let mut file_size: libc::rlimit = std::mem::zeroed();
            let mut cpu_time: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut file_size) != 0
                || libc::getrlimit(libc::RLIMIT_CPU, &mut cpu_time) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            file_size.rlim_cur = file_size.rlim_cur.min(256 * 1024 * 1024);
            cpu_time.rlim_cur = cpu_time.rlim_cur.min(30);
            if libc::setrlimit(libc::RLIMIT_FSIZE, &file_size) != 0
                || libc::setrlimit(libc::RLIMIT_CPU, &cpu_time) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            #[cfg(not(target_os = "macos"))]
            {
                let mut memory: libc::rlimit = std::mem::zeroed();
                if libc::getrlimit(libc::RLIMIT_AS, &mut memory) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                memory.rlim_cur = memory.rlim_cur.min(C_COMPILER_MEMORY_BYTES);
                if libc::setrlimit(libc::RLIMIT_AS, &memory) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn configure_c_command(_command: &mut std::process::Command, _scratch: &Path) {}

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

#[cfg(target_os = "macos")]
fn add_toolchain_args(
    command: &mut std::process::Command,
    compiler: &CCompilerIdentity,
    linking: bool,
) {
    let sysroot = compiler
        .sysroot_path
        .as_deref()
        .expect("verified macOS compiler identity has a sysroot");
    command.arg("-isysroot").arg(sysroot);
    if linking {
        let linker = compiler
            .linker_path
            .as_deref()
            .expect("verified macOS compiler identity has a linker");
        command.arg(format!("-fuse-ld={linker}"));
    }
}

#[cfg(not(target_os = "macos"))]
fn add_toolchain_args(
    _command: &mut std::process::Command,
    _compiler: &CCompilerIdentity,
    _linking: bool,
) {
}

fn native_admission_key(source_sha256: &str, arch: &str, compiler: &CCompilerIdentity) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"sema-cabi-v5-admission\0-O2\0-fPIC\0-shared\0");
    hasher.update(std::env::consts::OS.as_bytes());
    hasher.update(arch.as_bytes());
    hasher.update(source_sha256.as_bytes());
    hasher.update(compiler.path.as_bytes());
    for component in [
        Some(compiler.sha256.as_str()),
        compiler.linker_path.as_deref(),
        compiler.linker_sha256.as_deref(),
        compiler.sysroot_path.as_deref(),
        compiler.sysroot_settings_sha256.as_deref(),
        compiler.toolchain_manifest_sha256.as_deref(),
    ] {
        hasher.update(component.unwrap_or("none").as_bytes());
        hasher.update(b"\0");
    }
    format!("source:{:x}", hasher.finalize())
}

fn sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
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

fn read_stable_native_identity(path: &Path, max_bytes: u64) -> Result<(String, Vec<u8>), String> {
    let mut file = File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    verify_open_path(&file, path, false)?;
    let before = file
        .metadata()
        .map_err(|error| format!("stat {}: {error}", path.display()))?;
    let len = before.len();
    if len == 0 || len > max_bytes {
        return Err(format!("{} must be 1..={max_bytes} bytes", path.display()));
    }
    let mut hasher = Sha256::new();
    let mut header = Vec::with_capacity(4);
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        if header.len() < 4 {
            let needed = (4 - header.len()).min(count);
            header.extend_from_slice(&buffer[..needed]);
        }
        hasher.update(&buffer[..count]);
        total = total
            .checked_add(count as u64)
            .ok_or_else(|| format!("{} size overflow", path.display()))?;
        if total > max_bytes {
            return Err(format!("{} exceeds {max_bytes} bytes", path.display()));
        }
    }
    let after = file
        .metadata()
        .map_err(|error| format!("restat {}: {error}", path.display()))?;
    if total != len || !same_file_version(&before, &after) {
        return Err(format!("{} changed while being hashed", path.display()));
    }
    verify_open_path(&file, path, false)?;
    Ok((format!("{:x}", hasher.finalize()), header))
}

fn read_native_identity_for_approval(
    path: &Path,
    max_bytes: u64,
) -> Result<(String, Vec<u8>), String> {
    #[cfg(unix)]
    if verify_immutable_root_path(path, "C compiler").is_ok() {
        return read_cached_immutable_identity(path, max_bytes);
    }
    read_stable_native_identity(path, max_bytes)
}

fn read_cached_immutable_identity(
    path: &Path,
    max_bytes: u64,
) -> Result<(String, Vec<u8>), String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("inspect immutable tool {}: {error}", path.display()))?;
    if !metadata.file_type().is_file() || metadata.len() == 0 || metadata.len() > max_bytes {
        return Err(format!(
            "{} must be a 1..={max_bytes} byte regular file",
            path.display()
        ));
    }
    let cache = NATIVE_IDENTITY_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    {
        let identities = cache
            .lock()
            .map_err(|_| "native identity cache lock is poisoned".to_string())?;
        if let Some(cached) = identities.get(path) {
            if same_file_version(&cached.metadata, &metadata) {
                return Ok((cached.sha256.clone(), cached.header.clone()));
            }
        }
    }
    let (sha256, header) = read_stable_native_identity(path, max_bytes)?;
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("reinspect immutable tool {}: {error}", path.display()))?;
    let mut identities = cache
        .lock()
        .map_err(|_| "native identity cache lock is poisoned".to_string())?;
    if identities.len() >= MAX_NATIVE_IDENTITY_CACHE_ENTRIES && !identities.contains_key(path) {
        identities.clear();
    }
    identities.insert(
        path.to_path_buf(),
        CachedNativeIdentity {
            metadata,
            sha256: sha256.clone(),
            header: header.clone(),
        },
    );
    Ok((sha256, header))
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

#[cfg(unix)]
fn same_file_version(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    same_file(left, right)
        && left.len() == right.len()
        && left.mtime() == right.mtime()
        && left.mtime_nsec() == right.mtime_nsec()
        && left.ctime() == right.ctime()
        && left.ctime_nsec() == right.ctime_nsec()
}

#[cfg(not(unix))]
fn same_file(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    left.len() == right.len()
}

#[cfg(not(unix))]
fn same_file_version(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    same_file(left, right) && left.modified().ok() == right.modified().ok()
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
    fn c_abi_platform_policy_matches_the_qualified_release_matrix() {
        let source = require_qualified_c_abi_platform("c-source");
        let prebuilt = require_qualified_c_abi_platform("c-prebuilt");
        if cfg!(target_os = "macos") {
            assert!(source.is_ok());
            assert!(prebuilt.is_ok());
        } else if cfg!(all(unix, not(target_os = "macos"))) {
            assert!(source
                .unwrap_err()
                .contains("C source compilation is only qualified on macOS"));
            assert!(prebuilt.is_ok());
        } else if cfg!(windows) {
            assert!(source
                .unwrap_err()
                .contains("C ABI execution is disabled on Windows"));
            assert!(prebuilt
                .unwrap_err()
                .contains("C ABI execution is disabled on Windows"));
        } else {
            assert!(source.is_err());
            assert!(prebuilt.is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compiler_identity_rejects_scripts_and_detects_post_approval_replacement() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("sema-compiler-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let script = root.join("compiler-script");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(c_compiler_identity(script.to_str().unwrap())
            .unwrap_err()
            .contains("native executable"));

        let system = resolve_c_compiler().unwrap();
        verify_immutable_c_compiler_path(&system).unwrap();
        let copied = root.join("compiler");
        std::fs::copy(&system.path, &copied).unwrap();
        std::fs::set_permissions(&copied, std::fs::Permissions::from_mode(0o700)).unwrap();
        let admitted = c_compiler_identity(copied.to_str().unwrap()).unwrap();
        assert!(verify_immutable_c_compiler_path(&admitted)
            .unwrap_err()
            .contains("must be root-owned"));
        OpenOptions::new()
            .append(true)
            .open(&copied)
            .unwrap()
            .write_all(b"replacement")
            .unwrap();
        assert!(verify_c_compiler(&admitted)
            .unwrap_err()
            .contains("changed after approval"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_identity_rejects_xcrun_shims_and_binds_direct_toolchain() {
        let error = c_compiler_identity("/usr/bin/cc").unwrap_err();
        assert!(error.contains("xcrun launcher"), "{error}");
        let identity = c_compiler_identity(default_c_compiler()).unwrap();
        assert_eq!(identity.path, default_c_compiler());
        assert!(identity
            .linker_path
            .as_deref()
            .is_some_and(|path| path.ends_with("/usr/bin/ld")));
        assert!(identity
            .sysroot_path
            .as_deref()
            .is_some_and(|path| path.contains("/SDKs/MacOSX") && path.ends_with(".sdk")));
        assert_eq!(
            identity.toolchain_manifest_sha256.as_deref().map(str::len),
            Some(64)
        );
        verify_immutable_c_compiler_path(&identity).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn compiler_command_does_not_inherit_host_environment() {
        let scratch = private_artifact_dir().unwrap();
        let mut command = std::process::Command::new("/usr/bin/env");
        command.env("SEMA_C_COMPILER_UNTRUSTED", "must-not-cross");
        configure_c_command(&mut command, &scratch);
        let result = run_bounded_preconfigured(
            &mut command,
            "C environment test",
            C_IDENTITY_LIMITS,
            None,
            Some(C_COMPILER_MEMORY_BYTES),
        );
        cleanup_private_dir(&scratch);
        let output = result.unwrap();
        assert!(output.status.success());
        let environment = String::from_utf8(output.stdout).unwrap();
        assert!(!environment.contains("SEMA_C_COMPILER_UNTRUSTED"));
        assert!(environment.lines().any(|line| line == "LANG=C"));
        assert!(environment.lines().any(|line| line == "LC_ALL=C"));
        assert!(environment.lines().any(|line| line == "PATH=/usr/bin:/bin"));
        assert!(environment.lines().any(|line| line.starts_with("TMPDIR=")));
    }

    #[test]
    fn native_memory_key_separates_architectures_source_and_compiler() {
        let mut compiler = CCompilerIdentity {
            path: "/qualified/toolchain/cc".into(),
            sha256: "a".repeat(64),
            linker_path: Some("/qualified/toolchain/ld".into()),
            linker_sha256: Some("c".repeat(64)),
            sysroot_path: Some("/qualified/toolchain/sysroot".into()),
            sysroot_settings_sha256: Some("d".repeat(64)),
            toolchain_manifest_sha256: Some("e".repeat(64)),
        };
        let x86 = native_admission_key(&"a".repeat(64), "x86_64", &compiler);
        let arm = native_admission_key(&"a".repeat(64), "aarch64", &compiler);
        assert_ne!(x86, arm);
        assert_ne!(
            x86,
            native_admission_key(&"b".repeat(64), "x86_64", &compiler)
        );
        compiler.sha256 = "b".repeat(64);
        assert_ne!(
            x86,
            native_admission_key(&"a".repeat(64), "x86_64", &compiler)
        );
    }

    #[test]
    fn preprocessing_tracks_immutable_translation_snapshot() {
        let root = std::env::temp_dir().join(format!("sema-cabi-header-{}", std::process::id()));
        let src = root.join("kernel.c");
        std::fs::create_dir_all(&root).unwrap();
        let Ok(compiler) = resolve_c_compiler() else {
            let _ = std::fs::remove_dir_all(root);
            return;
        };
        let first_source = b"#define VALUE 1.0\ndouble f(void) { return VALUE; }";
        let Ok(first) = prepare_c(first_source, &src, std::env::consts::ARCH, &compiler) else {
            let _ = std::fs::remove_dir_all(root);
            return;
        };
        let second = prepare_c(
            b"#define VALUE 2.0\ndouble f(void) { return VALUE; }",
            &src,
            std::env::consts::ARCH,
            &compiler,
        )
        .unwrap();
        assert_ne!(sha256(&first.snapshot), sha256(&second.snapshot));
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
