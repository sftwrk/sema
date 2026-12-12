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
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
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
    /// Linux only: the GCC closure the verified driver reported before preparation approval.
    #[cfg(target_os = "linux")]
    pub gcc: Option<GccToolchainLayout>,
}

/// Where a qualified Linux GCC driver reads and runs its toolchain. Every path is canonical and
/// root-immutable; the toolchain manifest hashes each file, so approval binds the whole closure.
#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GccToolchainLayout {
    /// `-dumpmachine`; its architecture is the running process's.
    pub machine: String,
    /// SHA-256 of `-dumpspecs` (the built-in specs; GCC prints them before reading a specs file,
    /// which discovery confines to the hashed install directory).
    pub specs_sha256: String,
    /// `-print-prog-name=as` and its canonical resolution on the compiler PATH.
    pub assembler_query: String,
    pub assembler_path: String,
    /// `-print-prog-name=ld`, as collect2 resolves it on the compiler PATH.
    pub linker_query: String,
    /// Directory of `cc1`: compiler proper, `collect2`, `lto-wrapper`, the LTO plugin.
    pub libexec_dir: String,
    /// `-print-search-dirs` install directory: headers, crt objects, libgcc, specs.
    pub install_dir: String,
    /// Startfiles and libraries a shared C link resolves outside the two directories above.
    pub link_inputs: Vec<String>,
    /// Program and library search directories plus the compiler PATH. Each must stay
    /// root-immutable so nothing can be planted ahead of the bound files.
    pub search_dirs: Vec<String>,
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
    if cfg!(any(target_os = "macos", target_os = "linux"))
        || (cfg!(unix) && source_kind == "c-prebuilt")
    {
        Ok(())
    } else if cfg!(windows) {
        Err(
            "C ABI execution is disabled on Windows until loader dependency search, private ACLs, cleanup, and native toolchain identities are approval-bound"
                .into(),
        )
    } else if source_kind == "c-source" {
        Err(
            "C source compilation is qualified only on macOS and Linux; it is disabled on this platform until the complete compiler, linker, assembler, resource, specs, and sysroot closure is approval-bound"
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
    let mut identity = CCompilerIdentity {
        path: path.to_string(),
        sha256: digest,
        linker_path: None,
        linker_sha256: None,
        sysroot_path: None,
        sysroot_settings_sha256: None,
        toolchain_manifest_sha256: None,
        #[cfg(target_os = "linux")]
        gcc: None,
    };
    #[cfg(target_os = "macos")]
    populate_macos_toolchain_identity(&mut identity)?;
    #[cfg(target_os = "linux")]
    populate_gcc_toolchain_identity(&mut identity)?;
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
    #[cfg(target_os = "linux")]
    verify_gcc_toolchain(identity)?;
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
        &mut ToolchainBudget::default(),
    )?;
    entries.sort();
    Ok(manifest_digest(b"sema-macos-c-toolchain-v1\0", &entries))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn manifest_digest(domain: &[u8], entries: &[(String, String)]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    for (path, digest) in entries {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(digest.as_bytes());
        hasher.update(b"\0");
    }
    format!("{:x}", hasher.finalize())
}

/// File-count and byte ceilings shared by every tree of one toolchain manifest.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[derive(Default)]
struct ToolchainBudget {
    files: usize,
    bytes: u64,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn collect_toolchain_manifest_entries(
    root: &Path,
    resource_dir: &Path,
    entries: &mut Vec<(String, String)>,
    budget: &mut ToolchainBudget,
) -> Result<(), String> {
    let mut pending = vec![(resource_dir.to_path_buf(), 0_u8)];
    while let Some((directory, depth)) = pending.pop() {
        if depth > MAX_C_TOOLCHAIN_DEPTH {
            return Err("C toolchain resource directory exceeds the manifest depth limit".into());
        }
        verify_immutable_root_path(&directory, "C toolchain resource directory")?;
        let mut children = std::fs::read_dir(&directory)
            .map_err(|error| format!("read C resource directory {}: {error}", directory.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("read C resource entry: {error}"))?;
        children.sort_by_key(std::fs::DirEntry::path);
        for child in children {
            budget.files += 1;
            if budget.files > MAX_C_TOOLCHAIN_FILES {
                return Err("C toolchain manifest exceeds the file-count limit".into());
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
                let parent = path
                    .parent()
                    .ok_or_else(|| format!("C resource {} has no parent", path.display()))?;
                verify_immutable_root_path(parent, "C toolchain resource parent")?;
                let target = std::fs::read_link(&path)
                    .map_err(|error| format!("read C resource link {}: {error}", path.display()))?;
                entries.push((
                    format!("link:{relative}"),
                    sha256(target.as_os_str().as_encoded_bytes()),
                ));
            } else if metadata.is_dir() {
                pending.push((path, depth + 1));
            } else if metadata.is_file() {
                budget.bytes = budget
                    .bytes
                    .checked_add(metadata.len())
                    .ok_or_else(|| "C toolchain manifest size overflow".to_string())?;
                if budget.bytes > MAX_C_TOOLCHAIN_BYTES {
                    return Err("C toolchain manifest exceeds the byte limit".into());
                }
                verify_immutable_root_path(&path, "C toolchain resource")?;
                let (digest, _) = read_cached_immutable_identity(&path, MAX_C_COMPILER_BYTES)?;
                entries.push((relative, digest));
            } else {
                return Err(format!("unsupported C resource entry {}", path.display()));
            }
        }
    }
    Ok(())
}

/// GCC programs the driver runs for a shared C build (`required`) or on the LTO path. Each must
/// resolve into the hashed libexec or install directory.
#[cfg(target_os = "linux")]
const GCC_INTERNAL_PROGRAMS: &[(&str, bool)] =
    &[("collect2", true), ("lto-wrapper", false), ("lto1", false)];

/// The LTO plugin ld loads; GCC finds it on the program search path by readability alone.
#[cfg(target_os = "linux")]
const GCC_LTO_PLUGIN: &str = "liblto_plugin.so";

/// Names collect2 tries before `ld`; a qualified layout has none of them.
#[cfg(target_os = "linux")]
const GCC_LINKER_INDIRECTIONS: &[&str] = &["real-ld", "collect-ld"];

/// Startfiles every `-shared` C link reads. A bare answer would make ld search its working
/// directory and `-L` path, so each must resolve to an absolute file.
#[cfg(target_os = "linux")]
const GCC_STARTFILES: &[&str] = &["crti.o", "crtn.o", "crtbeginS.o", "crtendS.o"];

/// Libraries a `-shared` C link reads (`.so` and `.a` of each `-l`, so the one ld picks is always
/// bound). Ones inside the hashed directories need no separate entry.
#[cfg(target_os = "linux")]
const GCC_LINK_LIBRARIES: &[&str] = &[
    "libgcc.so",
    "libgcc.a",
    "libgcc_s.so",
    "libgcc_s.a",
    "libgcc_s.so.1",
    "libc.so",
    "libc.a",
    "libc_nonshared.a",
];

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
struct GccSearchDirs {
    install: String,
    programs: Vec<String>,
    libraries: Vec<String>,
}

#[cfg(target_os = "linux")]
struct GccDigests {
    manifest: String,
    linker: String,
    sysroot: String,
}

/// What identity discovery reads from the host; the system implementation queries the verified
/// driver and the filesystem, tests substitute answers.
#[cfg(target_os = "linux")]
trait GccHost {
    /// One side-effect-free driver query (`--version`, `-dump*`, `-print-*`).
    fn query(&self, query: &str) -> Result<String, String>;
    fn canonical(&self, raw: &str, label: &str) -> Result<PathBuf, String>;
    /// A `-print-prog-name` answer resolved as the driver will run it.
    fn program(&self, answer: &str, label: &str) -> Result<PathBuf, String>;
    /// The first readable `name` in `dirs`, in order.
    fn first_readable(&self, dirs: &[String], name: &str) -> Option<String>;
}

#[cfg(target_os = "linux")]
struct SystemGcc<'a>(&'a CCompilerIdentity);

#[cfg(target_os = "linux")]
impl GccHost for SystemGcc<'_> {
    fn query(&self, query: &str) -> Result<String, String> {
        gcc_query(self.0, query)
    }

    fn canonical(&self, raw: &str, label: &str) -> Result<PathBuf, String> {
        canonical_toolchain_path(raw, label)
    }

    fn program(&self, answer: &str, label: &str) -> Result<PathBuf, String> {
        resolve_gcc_program(answer, label)
    }

    fn first_readable(&self, dirs: &[String], name: &str) -> Option<String> {
        dirs.iter()
            .map(|directory| Path::new(directory).join(name))
            .find(|path| path.is_file() && File::open(path).is_ok())
            .map(|path| path.to_string_lossy().into_owned())
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
struct GccPlan {
    layout: GccToolchainLayout,
    linker: PathBuf,
}

/// Linux identity discovery. Runs only after the discovery approval and only side-effect-free
/// driver queries, under the cleared, bounded compiler environment, on a driver that is already
/// verified root-immutable and hashed. The source reaches no toolchain program before the
/// preparation approval, which binds everything recorded here.
#[cfg(target_os = "linux")]
fn populate_gcc_toolchain_identity(identity: &mut CCompilerIdentity) -> Result<(), String> {
    verify_immutable_root_path(Path::new(&identity.path), "C compiler")?;
    let plan = plan_gcc_toolchain(&SystemGcc(identity), &identity.path)?;
    let linker_path = path_string(&plan.linker, "C linker")?;
    let digests = gcc_toolchain_digests(identity, &plan.layout, &linker_path)?;
    identity.linker_path = Some(linker_path);
    identity.linker_sha256 = Some(digests.linker);
    identity.sysroot_path = Some("/".into());
    identity.sysroot_settings_sha256 = Some(digests.sysroot);
    identity.toolchain_manifest_sha256 = Some(digests.manifest);
    identity.gcc = Some(plan.layout);
    Ok(())
}

/// Decide the closure from the driver's own answers, refusing every layout whose programs,
/// plugin, specs, or startfiles could come from outside what the manifest hashes.
#[cfg(target_os = "linux")]
fn plan_gcc_toolchain(host: &dyn GccHost, driver: &str) -> Result<GccPlan, String> {
    require_gcc_driver(&host.query("--version")?, driver)?;
    let machine = host.query("-dumpmachine")?;
    require_native_machine(&machine)?;
    let sysroot = host.query("-print-sysroot")?;
    if !sysroot.is_empty() {
        return Err(format!(
            "GCC toolchains with a sysroot ({sysroot}) are not qualified for C source bridges"
        ));
    }
    let specs = host.query("-dumpspecs")?;
    let dirs = parse_gcc_search_dirs(&host.query("-print-search-dirs")?)?;
    let install_dir = host.canonical(&dirs.install, "GCC install directory")?;
    let cc1 = host.query("-print-prog-name=cc1")?;
    if !cc1.starts_with('/') {
        return Err(format!("GCC driver {driver} cannot locate cc1"));
    }
    let cc1 = host.canonical(&cc1, "GCC cc1")?;
    let libexec_dir = cc1
        .parent()
        .ok_or_else(|| "GCC cc1 has no parent directory".to_string())?
        .to_path_buf();
    let trees = [libexec_dir.as_path(), install_dir.as_path()];
    let inside = |path: &Path| trees.iter().any(|tree| path.starts_with(tree));
    for (program, required) in GCC_INTERNAL_PROGRAMS {
        let answer = host.query(&format!("-print-prog-name={program}"))?;
        if answer.starts_with('/') {
            let resolved = host.canonical(&answer, "GCC internal program")?;
            if !inside(&resolved) {
                return Err(format!(
                    "GCC {program} ({}) lies outside the bound toolchain directories",
                    resolved.display()
                ));
            }
        } else if *required {
            return Err(format!("GCC driver {driver} cannot locate {program}"));
        }
    }
    if let Some(plugin) = host.first_readable(&dirs.programs, GCC_LTO_PLUGIN) {
        let resolved = host.canonical(&plugin, "GCC LTO plugin")?;
        if !inside(&resolved) {
            return Err(format!(
                "GCC LTO plugin ({}) lies outside the bound toolchain directories",
                resolved.display()
            ));
        }
    }
    for name in GCC_LINKER_INDIRECTIONS {
        let answer = host.query(&format!("-print-prog-name={name}"))?;
        if answer != *name {
            return Err(format!(
                "GCC linker indirection {answer} is not qualified for C source bridges"
            ));
        }
    }
    let assembler_query = host.query("-print-prog-name=as")?;
    let assembler = host.program(&assembler_query, "C assembler")?;
    let linker_query = host.query("-print-prog-name=ld")?;
    let linker = host.program(&linker_query, "C linker")?;
    let specs_file = host.query("-print-file-name=specs")?;
    if specs_file.starts_with('/')
        && !host
            .canonical(&specs_file, "GCC specs file")?
            .starts_with(&install_dir)
    {
        return Err(format!(
            "GCC specs file {specs_file} lies outside the bound install directory"
        ));
    }
    let mut link_inputs = BTreeSet::new();
    for (name, required) in GCC_STARTFILES
        .iter()
        .map(|name| (name, true))
        .chain(GCC_LINK_LIBRARIES.iter().map(|name| (name, false)))
    {
        let answer = host.query(&format!("-print-file-name={name}"))?;
        if !answer.starts_with('/') {
            if required {
                return Err(format!(
                    "GCC driver {driver} cannot locate the startfile {name}"
                ));
            }
            continue;
        }
        let resolved = host.canonical(&answer, "C link input")?;
        if !inside(&resolved) {
            link_inputs.insert(path_string(&resolved, "C link input")?);
        }
    }
    let mut search_dirs: Vec<String> = dirs
        .programs
        .into_iter()
        .chain(dirs.libraries)
        .chain(C_COMMAND_PATH.split(':').map(str::to_string))
        .collect();
    search_dirs.sort();
    search_dirs.dedup();
    Ok(GccPlan {
        layout: GccToolchainLayout {
            machine,
            specs_sha256: sha256(specs.as_bytes()),
            assembler_query,
            assembler_path: path_string(&assembler, "C assembler")?,
            linker_query,
            libexec_dir: path_string(&libexec_dir, "GCC libexec directory")?,
            install_dir: path_string(&install_dir, "GCC install directory")?,
            link_inputs: link_inputs.into_iter().collect(),
            search_dirs,
        },
        linker,
    })
}

#[cfg(target_os = "linux")]
fn verify_gcc_toolchain(identity: &CCompilerIdentity) -> Result<(), String> {
    let (
        Some(layout),
        Some(linker_path),
        Some(linker_sha256),
        Some(sysroot_sha256),
        Some(manifest),
    ) = (
        identity.gcc.as_ref(),
        identity.linker_path.as_deref(),
        identity.linker_sha256.as_deref(),
        identity.sysroot_settings_sha256.as_deref(),
        identity.toolchain_manifest_sha256.as_deref(),
    )
    else {
        return Err("Linux C source compilation requires approval-bound GCC driver, assembler, linker, resource, specs, and sysroot identities".into());
    };
    if path_string(
        &resolve_gcc_program(&layout.assembler_query, "C assembler")?,
        "C assembler",
    )? != layout.assembler_path
    {
        return Err("Linux C assembler resolution changed after approval".into());
    }
    if path_string(
        &resolve_gcc_program(&layout.linker_query, "C linker")?,
        "C linker",
    )? != linker_path
    {
        return Err("Linux C linker resolution changed after approval".into());
    }
    let digests = gcc_toolchain_digests(identity, layout, linker_path)?;
    if digests.linker != linker_sha256 {
        return Err("Linux C linker identity changed after approval".into());
    }
    if digests.sysroot != sysroot_sha256 {
        return Err("Linux C sysroot link inputs changed after approval".into());
    }
    if digests.manifest != manifest {
        return Err("Linux C toolchain manifest changed after approval".into());
    }
    Ok(())
}

/// Hash the recorded closure: driver, machine, specs, assembler, linker, the libexec and install
/// trees, and the link inputs (also digested alone as the sysroot identity).
#[cfg(target_os = "linux")]
fn gcc_toolchain_digests(
    identity: &CCompilerIdentity,
    layout: &GccToolchainLayout,
    linker_path: &str,
) -> Result<GccDigests, String> {
    for directory in &layout.search_dirs {
        verify_toolchain_search_dir(directory)?;
    }
    let mut entries = vec![
        ("driver".to_string(), identity.sha256.clone()),
        ("machine".to_string(), sha256(layout.machine.as_bytes())),
        ("specs".to_string(), layout.specs_sha256.clone()),
    ];
    entries.push((
        format!("assembler:{}", layout.assembler_path),
        native_tool_digest(Path::new(&layout.assembler_path), "C assembler")?,
    ));
    let linker = native_tool_digest(Path::new(linker_path), "C linker")?;
    entries.push((format!("linker:{linker_path}"), linker.clone()));
    let mut budget = ToolchainBudget::default();
    for directory in gcc_manifest_trees(&layout.libexec_dir, &layout.install_dir) {
        let root = Path::new(directory);
        let mut tree = Vec::new();
        collect_toolchain_manifest_entries(root, root, &mut tree, &mut budget)?;
        entries.extend(tree.into_iter().map(|(relative, digest)| {
            let label = match relative.strip_prefix("link:") {
                Some(link) => format!("link:{directory}/{link}"),
                None => format!("{directory}/{relative}"),
            };
            (label, digest)
        }));
    }
    let mut sysroot = Vec::with_capacity(layout.link_inputs.len());
    for input in &layout.link_inputs {
        let path = Path::new(input);
        verify_immutable_root_path(path, "C link input")?;
        let (digest, _) = read_cached_immutable_identity(path, MAX_C_TOOLCHAIN_BYTES)?;
        sysroot.push((format!("link:{input}"), digest));
    }
    sysroot.sort();
    let sysroot_digest = manifest_digest(b"sema-linux-c-sysroot-v1\0", &sysroot);
    entries.extend(sysroot);
    entries.sort();
    Ok(GccDigests {
        manifest: manifest_digest(b"sema-linux-c-toolchain-v1\0", &entries),
        linker,
        sysroot: sysroot_digest,
    })
}

/// One side-effect-free driver query (`--version`, `-dump*`, `-print-*`) under the compiler's
/// cleared, bounded environment; the driver's digest is rechecked before and after it runs.
#[cfg(target_os = "linux")]
fn gcc_query(identity: &CCompilerIdentity, query: &str) -> Result<String, String> {
    verify_c_compiler(identity)?;
    let scratch = private_artifact_dir()?;
    let mut command = std::process::Command::new(&identity.path);
    command.arg(query);
    configure_c_command(&mut command, &scratch);
    let result = run_bounded_preconfigured(
        &mut command,
        "C compiler query",
        C_IDENTITY_LIMITS,
        None,
        Some(C_COMPILER_MEMORY_BYTES),
    );
    cleanup_private_dir(&scratch);
    let output = result.map_err(|error| {
        format!(
            "C compiler query {query} failed for {}: {error}",
            identity.path
        )
    })?;
    if !output.status.success() {
        return Err(format!(
            "C compiler query {query} failed for {}: {}",
            identity.path,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let answer = String::from_utf8(output.stdout)
        .map_err(|_| format!("C compiler query {query} answered non-UTF-8 output"))?;
    verify_c_compiler(identity)?;
    Ok(answer.trim_end_matches('\n').to_string())
}

#[cfg(target_os = "linux")]
fn require_gcc_driver(version: &str, path: &str) -> Result<(), String> {
    // GCC opens with `<program> (<package version>) <version>`; other GNU tools (ccache) do not.
    let banner = version.lines().next().unwrap_or_default();
    let gcc_banner = banner.split_once(") ").is_some_and(|(program, rest)| {
        program.contains(" (") && rest.starts_with(|c: char| c.is_ascii_digit())
    });
    if !gcc_banner
        || version.to_ascii_lowercase().contains("clang")
        || !version.contains("Free Software Foundation")
    {
        return Err(format!(
            "Linux C source compilation is qualified only for the GCC driver; {path} is not GCC"
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn require_native_machine(machine: &str) -> Result<(), String> {
    let well_formed = !machine.is_empty()
        && machine
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && machine.split('-').skip(1).any(|part| part == "linux");
    if well_formed && machine.split('-').next() == Some(std::env::consts::ARCH) {
        Ok(())
    } else {
        Err(format!(
            "GCC target {machine:?} is not the native {} Linux target",
            std::env::consts::ARCH
        ))
    }
}

#[cfg(target_os = "linux")]
fn parse_gcc_search_dirs(text: &str) -> Result<GccSearchDirs, String> {
    let split = |list: &str| -> Vec<String> {
        list.split(':')
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (mut install, mut programs, mut libraries) = (None, None, None);
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("install: ") {
            install = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("programs: =") {
            programs = Some(split(value));
        } else if let Some(value) = line.strip_prefix("libraries: =") {
            libraries = Some(split(value));
        }
    }
    let (Some(install), Some(programs), Some(libraries)) = (install, programs, libraries) else {
        return Err("GCC -print-search-dirs lacks install, programs, or libraries".into());
    };
    if std::iter::once(&install)
        .chain(&programs)
        .chain(&libraries)
        .any(|entry| !entry.starts_with('/'))
    {
        return Err("GCC search directories must be absolute".into());
    }
    Ok(GccSearchDirs {
        install,
        programs,
        libraries,
    })
}

/// Resolve a `-print-prog-name` answer as the driver will: an absolute path as is, a bare name
/// on the compiler PATH (the same list `configure_c_command` passes).
#[cfg(target_os = "linux")]
fn resolve_gcc_program(answer: &str, label: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;

    let candidate = if answer.starts_with('/') {
        PathBuf::from(answer)
    } else if answer.is_empty() || answer.contains('/') {
        return Err(format!(
            "{label} answer {answer:?} is neither absolute nor a bare name"
        ));
    } else {
        C_COMMAND_PATH
            .split(':')
            .map(|directory| Path::new(directory).join(answer))
            .find(|path| {
                std::fs::metadata(path)
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
            .ok_or_else(|| {
                format!("{label} ({answer}) is not on the compiler PATH {C_COMMAND_PATH}")
            })?
    };
    let resolved = canonical_toolchain_path(&candidate.to_string_lossy(), label)?;
    verify_immutable_root_path(&resolved, label)?;
    Ok(resolved)
}

#[cfg(target_os = "linux")]
fn canonical_toolchain_path(raw: &str, label: &str) -> Result<PathBuf, String> {
    Path::new(raw)
        .canonicalize()
        .map_err(|error| format!("resolve {label} {raw}: {error}"))
}

#[cfg(target_os = "linux")]
fn native_tool_digest(path: &Path, label: &str) -> Result<String, String> {
    verify_immutable_root_path(path, label)?;
    let (digest, header) = read_cached_immutable_identity(path, MAX_C_COMPILER_BYTES)?;
    if !is_native_executable(&header) {
        return Err(format!(
            "{label} {} is not a native executable",
            path.display()
        ));
    }
    Ok(digest)
}

/// The hashed toolchain trees. One inside the other (`--libexecdir=/usr/lib`, as in GCC 11 on
/// Ubuntu 22.04, where `cc1` sits in the install directory) is walked once, as part of the outer.
#[cfg(target_os = "linux")]
fn gcc_manifest_trees<'a>(libexec: &'a str, install: &'a str) -> Vec<&'a str> {
    if Path::new(install).starts_with(libexec) {
        vec![libexec]
    } else if Path::new(libexec).starts_with(install) {
        vec![install]
    } else {
        vec![libexec, install]
    }
}

/// A search directory may not exist; then its nearest existing ancestor must be root-immutable,
/// so only root could create it ahead of the bound files.
#[cfg(target_os = "linux")]
fn verify_toolchain_search_dir(raw: &str) -> Result<(), String> {
    // Components drop a trailing `/`, through which lstat would follow a dangling last link.
    let mut candidate: PathBuf = Path::new(raw).components().collect();
    loop {
        match candidate.canonicalize() {
            Ok(existing) => {
                return verify_immutable_root_path(&existing, "C toolchain search directory")
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                if std::fs::symlink_metadata(&candidate).is_ok() {
                    return Err(format!(
                        "C toolchain search directory {raw} passes through the dangling entry {}",
                        candidate.display()
                    ));
                }
                if !candidate.pop() {
                    return Err(format!(
                        "C toolchain search directory {raw} has no existing ancestor"
                    ));
                }
            }
            Err(error) => {
                return Err(format!(
                    "resolve C toolchain search directory {raw}: {error}"
                ))
            }
        }
    }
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
        let Some(effect_scope) = target.effect_scope(name) else {
            return Err(BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "CAbiError",
                "C bridge target has no live backend family",
            )));
        };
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
#[cfg(any(target_os = "macos", target_os = "linux"))]
const MAX_C_TOOLCHAIN_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(any(target_os = "macos", target_os = "linux"))]
const MAX_C_TOOLCHAIN_FILES: usize = 4096;
#[cfg(any(target_os = "macos", target_os = "linux"))]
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
/// The only PATH a compiler subprocess sees; Linux assembler/linker resolution uses it too.
#[cfg(unix)]
const C_COMMAND_PATH: &str = "/usr/bin:/bin";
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
        .env("PATH", C_COMMAND_PATH)
        .env("TEMP", scratch)
        .env("TMP", scratch)
        .env("TMPDIR", scratch)
        // ld opens bare linker-script members from its working directory first; never the project.
        .current_dir(scratch);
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
    // Compiler children run inside this directory, so a relative TMPDIR must not stay relative.
    let base = std::env::temp_dir();
    let base = if base.is_absolute() {
        base
    } else {
        std::env::current_dir()
            .map_err(|error| format!("resolve the temporary directory: {error}"))?
            .join(base)
    };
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
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            assert!(source.is_ok());
            assert!(prebuilt.is_ok());
        } else if cfg!(unix) {
            assert!(source
                .unwrap_err()
                .contains("C source compilation is qualified only on macOS and Linux"));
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

    #[cfg(target_os = "linux")]
    fn system_gcc_identity() -> Option<CCompilerIdentity> {
        let system = Path::new("/usr/bin/cc").canonicalize().ok();
        let on_path = std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path)
                .map(|directory| directory.join("cc"))
                .find(|candidate| candidate.is_file())
                .and_then(|candidate| candidate.canonicalize().ok())
        });
        if system.is_none() || std::env::var_os("CC").is_some() || on_path != system {
            eprintln!("skipping Linux GCC identity test: the resolved cc is not /usr/bin/cc");
            return None;
        }
        Some(resolve_c_compiler().unwrap_or_else(|error| panic!("{error}")))
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_gcc_identity_binds_driver_assembler_linker_resources_specs_and_sysroot() {
        let Some(identity) = system_gcc_identity() else {
            return;
        };
        let layout = identity
            .gcc
            .as_ref()
            .expect("Linux identity records its GCC layout");
        assert!(layout.machine.starts_with(std::env::consts::ARCH));
        assert_eq!(layout.specs_sha256.len(), 64);
        assert!(Path::new(&layout.libexec_dir).join("cc1").is_file());
        assert!(Path::new(&layout.libexec_dir).join("collect2").is_file());
        assert!(Path::new(&layout.install_dir).join("crtbeginS.o").is_file());
        assert!(Path::new(&layout.assembler_path).is_absolute());
        assert!(layout
            .link_inputs
            .iter()
            .any(|path| path.ends_with("/crti.o")));
        assert!(layout
            .link_inputs
            .iter()
            .any(|path| path.ends_with("/libc.so")));
        assert!(layout
            .search_dirs
            .iter()
            .any(|directory| directory == "/usr/bin"));
        assert!(identity
            .linker_path
            .as_deref()
            .is_some_and(|path| path.starts_with('/')));
        assert_eq!(identity.linker_sha256.as_deref().map(str::len), Some(64));
        assert_eq!(identity.sysroot_path.as_deref(), Some("/"));
        assert_eq!(
            identity.sysroot_settings_sha256.as_deref().map(str::len),
            Some(64)
        );
        assert_eq!(
            identity.toolchain_manifest_sha256.as_deref().map(str::len),
            Some(64)
        );
        verify_immutable_c_compiler_path(&identity).unwrap();
        let key = native_admission_key(&"a".repeat(64), std::env::consts::ARCH, &identity);
        let mut changed = identity.clone();
        changed.toolchain_manifest_sha256 = Some("0".repeat(64));
        assert_ne!(
            key,
            native_admission_key(&"a".repeat(64), std::env::consts::ARCH, &changed)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_gcc_identity_detects_changes_after_approval() {
        let Some(identity) = system_gcc_identity() else {
            return;
        };
        let mut manifest = identity.clone();
        manifest.toolchain_manifest_sha256 = Some("0".repeat(64));
        assert!(verify_immutable_c_compiler_path(&manifest)
            .unwrap_err()
            .contains("Linux C toolchain manifest changed after approval"));
        let mut linker = identity.clone();
        linker.linker_sha256 = Some("0".repeat(64));
        assert!(verify_immutable_c_compiler_path(&linker)
            .unwrap_err()
            .contains("Linux C linker identity changed after approval"));
        let mut sysroot = identity.clone();
        sysroot.sysroot_settings_sha256 = Some("0".repeat(64));
        assert!(verify_immutable_c_compiler_path(&sysroot)
            .unwrap_err()
            .contains("Linux C sysroot link inputs changed after approval"));
        let mut assembler = identity.clone();
        if let Some(layout) = assembler.gcc.as_mut() {
            layout.assembler_query = "ld".into();
        }
        assert!(verify_immutable_c_compiler_path(&assembler)
            .unwrap_err()
            .contains("Linux C assembler resolution changed after approval"));
        let mut unbound = identity;
        unbound.gcc = None;
        assert!(verify_immutable_c_compiler_path(&unbound)
            .unwrap_err()
            .contains("requires approval-bound GCC"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_driver_must_be_root_immutable_before_it_is_queried() {
        use std::os::unix::fs::PermissionsExt;

        let Some(system) = system_gcc_identity() else {
            return;
        };
        let root = std::env::temp_dir().join(format!("sema-linux-cc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // World-writable, so the refusal holds for a root runner too.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();
        let copied = root.join("cc");
        std::fs::copy(&system.path, &copied).unwrap();
        std::fs::set_permissions(&copied, std::fs::Permissions::from_mode(0o700)).unwrap();
        let error = c_compiler_identity(copied.to_str().unwrap()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(error.contains("must be root-owned"), "{error}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_link_inputs_and_search_dirs_must_stay_root_immutable() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let root = std::env::temp_dir().join(format!("sema-linux-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();
        let planted = root.join("libc.so");
        std::fs::write(&planted, b"GROUP ( /lib/libc.so.6 )\n").unwrap();
        symlink(root.join("missing"), root.join("dangling")).unwrap();
        let writable = verify_toolchain_search_dir(root.to_str().unwrap()).unwrap_err();
        let dangling =
            verify_toolchain_search_dir(root.join("dangling/lib").to_str().unwrap()).unwrap_err();
        assert!(writable.contains("must be root-owned"), "{writable}");
        let trailing =
            verify_toolchain_search_dir(&format!("{}/", root.join("dangling").display()))
                .unwrap_err();
        assert!(dangling.contains("dangling entry"), "{dangling}");
        assert!(trailing.contains("dangling entry"), "{trailing}");
        verify_toolchain_search_dir("/usr/sema-absent-search-dir/lib/").unwrap();
        if let Some(identity) = system_gcc_identity() {
            let mut extended = identity;
            if let Some(layout) = extended.gcc.as_mut() {
                layout
                    .link_inputs
                    .push(planted.to_string_lossy().into_owned());
            }
            let error = verify_immutable_c_compiler_path(&extended).unwrap_err();
            assert!(error.contains("must be root-owned"), "{error}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Driver answers for an Ubuntu-like layout; tests override single queries.
    #[cfg(target_os = "linux")]
    struct FakeGcc(std::collections::HashMap<String, String>);

    #[cfg(target_os = "linux")]
    impl FakeGcc {
        fn ubuntu() -> Self {
            let arch = std::env::consts::ARCH;
            let lib = "/usr/lib/gcc/t/13";
            let exec = "/usr/libexec/gcc/t/13";
            let mut answers = std::collections::HashMap::new();
            for (query, answer) in [
                ("--version".to_string(), "gcc (Ubuntu 13.3.0) 13.3.0\nCopyright (C) 2023 Free Software Foundation, Inc.".to_string()),
                ("-dumpmachine".into(), format!("{arch}-linux-gnu")),
                ("-print-sysroot".into(), String::new()),
                ("-dumpspecs".into(), "*asm:\n".into()),
                ("-print-search-dirs".into(), format!("install: {lib}/\nprograms: ={exec}/:/usr/libexec/gcc/t/\nlibraries: ={lib}/:/usr/lib/t/\n")),
                ("-print-prog-name=cc1".into(), format!("{exec}/cc1")),
                ("-print-prog-name=collect2".into(), format!("{exec}/collect2")),
                ("-print-prog-name=lto-wrapper".into(), format!("{exec}/lto-wrapper")),
                ("-print-file-name=crti.o".into(), "/usr/lib/t/crti.o".into()),
                ("-print-file-name=crtn.o".into(), "/usr/lib/t/crtn.o".into()),
                ("-print-file-name=crtbeginS.o".into(), format!("{lib}/crtbeginS.o")),
                ("-print-file-name=crtendS.o".into(), format!("{lib}/crtendS.o")),
                ("-print-file-name=libgcc.a".into(), format!("{lib}/libgcc.a")),
                ("-print-file-name=libc.so".into(), "/usr/lib/t/libc.so".into()),
                ("-print-file-name=libc_nonshared.a".into(), "/usr/lib/t/libc_nonshared.a".into()),
            ] {
                answers.insert(query, answer);
            }
            Self(answers)
        }

        fn with(mut self, query: &str, answer: &str) -> Self {
            self.0.insert(query.into(), answer.into());
            self
        }
    }

    #[cfg(target_os = "linux")]
    impl GccHost for FakeGcc {
        fn query(&self, query: &str) -> Result<String, String> {
            if let Some(answer) = self.0.get(query) {
                return Ok(answer.clone());
            }
            Ok(query
                .strip_prefix("-print-prog-name=")
                .or_else(|| query.strip_prefix("-print-file-name="))
                .unwrap_or_default()
                .to_string())
        }

        fn canonical(&self, raw: &str, _label: &str) -> Result<PathBuf, String> {
            Ok(PathBuf::from(raw))
        }

        fn program(&self, answer: &str, _label: &str) -> Result<PathBuf, String> {
            Ok(Path::new("/usr/bin").join(answer))
        }

        fn first_readable(&self, _dirs: &[String], name: &str) -> Option<String> {
            self.0.get(&format!("readable:{name}")).cloned()
        }
    }

    #[cfg(target_os = "linux")]
    fn plan_error(host: FakeGcc) -> String {
        plan_gcc_toolchain(&host, "/usr/bin/gcc").unwrap_err()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gcc_plan_binds_the_reported_layout() {
        let plan = plan_gcc_toolchain(
            &FakeGcc::ubuntu().with(
                "readable:liblto_plugin.so",
                "/usr/libexec/gcc/t/13/liblto_plugin.so",
            ),
            "/usr/bin/gcc",
        )
        .unwrap();
        assert_eq!(plan.layout.libexec_dir, "/usr/libexec/gcc/t/13");
        assert_eq!(plan.layout.install_dir, "/usr/lib/gcc/t/13/");
        assert_eq!(plan.layout.assembler_path, "/usr/bin/as");
        assert_eq!(plan.linker, Path::new("/usr/bin/ld"));
        assert_eq!(
            plan.layout.link_inputs,
            vec![
                "/usr/lib/t/crti.o",
                "/usr/lib/t/crtn.o",
                "/usr/lib/t/libc.so",
                "/usr/lib/t/libc_nonshared.a"
            ]
        );
        for directory in ["/usr/libexec/gcc/t/", "/usr/lib/t/", "/usr/bin", "/bin"] {
            assert!(plan
                .layout
                .search_dirs
                .iter()
                .any(|entry| entry == directory));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gcc_plan_refuses_closure_escapes() {
        let cases = [
            (
                FakeGcc::ubuntu().with("-print-prog-name=cc1", "cc1"),
                "cannot locate cc1",
            ),
            (
                FakeGcc::ubuntu().with("-print-prog-name=collect2", "collect2"),
                "cannot locate collect2",
            ),
            (
                FakeGcc::ubuntu().with("-print-prog-name=collect2", "/opt/gcc/collect2"),
                "GCC collect2 (/opt/gcc/collect2) lies outside",
            ),
            (
                FakeGcc::ubuntu().with("-print-prog-name=lto1", "/usr/libexec/gcc/t/lto1"),
                "GCC lto1 (/usr/libexec/gcc/t/lto1) lies outside",
            ),
            (
                FakeGcc::ubuntu().with(
                    "readable:liblto_plugin.so",
                    "/usr/libexec/gcc/t/liblto_plugin.so",
                ),
                "GCC LTO plugin (/usr/libexec/gcc/t/liblto_plugin.so) lies outside",
            ),
            (
                FakeGcc::ubuntu().with("-print-prog-name=real-ld", "/usr/libexec/gcc/t/real-ld"),
                "linker indirection /usr/libexec/gcc/t/real-ld",
            ),
            (
                FakeGcc::ubuntu().with(
                    "-print-prog-name=collect-ld",
                    "/usr/libexec/gcc/t/13/collect-ld",
                ),
                "linker indirection /usr/libexec/gcc/t/13/collect-ld",
            ),
            (
                FakeGcc::ubuntu().with("-print-file-name=specs", "/usr/lib/t/specs"),
                "specs file /usr/lib/t/specs lies outside",
            ),
            (
                FakeGcc::ubuntu().with("-print-file-name=crtbeginS.o", "crtbeginS.o"),
                "cannot locate the startfile crtbeginS.o",
            ),
            (
                FakeGcc::ubuntu().with("-print-sysroot", "/opt/sysroot"),
                "with a sysroot",
            ),
            (
                FakeGcc::ubuntu().with("--version", "clang version 18.1.3"),
                "qualified only for the GCC driver",
            ),
            (
                FakeGcc::ubuntu().with("-dumpmachine", "x86_64-w64-mingw32"),
                "is not the native",
            ),
        ];
        for (host, expected) in cases {
            let error = plan_error(host);
            assert!(error.contains(expected), "{expected}: {error}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gcc_manifest_walks_nested_toolchain_trees_once() {
        let (libexec, install) = ("/usr/libexec/gcc/t/13", "/usr/lib/gcc/t/13");
        assert_eq!(gcc_manifest_trees(libexec, install), vec![libexec, install]);
        assert_eq!(gcc_manifest_trees(install, install), vec![install]);
        assert_eq!(gcc_manifest_trees("/usr/lib", install), vec!["/usr/lib"]);
        assert_eq!(
            gcc_manifest_trees(install, "/usr/lib/gcc"),
            vec!["/usr/lib/gcc"]
        );
        assert_eq!(
            gcc_manifest_trees("/usr/lib/gcc/t/1", "/usr/lib/gcc/t/13"),
            vec!["/usr/lib/gcc/t/1", "/usr/lib/gcc/t/13"]
        );
        // GCC 11 on Ubuntu 22.04: cc1, collect2 and the LTO programs live in the install directory.
        let lib = "/usr/lib/gcc/t/13";
        let plan = plan_gcc_toolchain(
            &FakeGcc::ubuntu()
                .with("-print-prog-name=cc1", &format!("{lib}/cc1"))
                .with("-print-prog-name=collect2", &format!("{lib}/collect2"))
                .with(
                    "-print-prog-name=lto-wrapper",
                    &format!("{lib}/lto-wrapper"),
                )
                .with(
                    "readable:liblto_plugin.so",
                    &format!("{lib}/liblto_plugin.so"),
                ),
            "/usr/bin/gcc",
        )
        .unwrap();
        assert_eq!(plan.layout.libexec_dir, lib);
        assert_eq!(
            gcc_manifest_trees(&plan.layout.libexec_dir, &plan.layout.install_dir),
            vec![lib]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gcc_driver_answers_are_parsed_strictly() {
        let gcc = "cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0\nCopyright (C) 2023 Free Software Foundation, Inc.\n";
        assert!(require_gcc_driver(gcc, "/usr/bin/gcc").is_ok());
        let clang = "Ubuntu clang version 18.1.3\nTarget: x86_64-pc-linux-gnu\n";
        assert!(require_gcc_driver(clang, "/usr/bin/clang")
            .unwrap_err()
            .contains("qualified only for the GCC driver"));
        let arch = std::env::consts::ARCH;
        let red_hat = "gcc (GCC) 13.2.1 20231205 (Red Hat 13.2.1-6)\nCopyright (C) 2023 Free Software Foundation, Inc.\n";
        assert!(require_gcc_driver(red_hat, "/usr/bin/gcc").is_ok());
        let ccache = "ccache version 4.9.1\nCopyright (C) 2002-2007 Andrew Tridgell\nThis program is free software; see the GNU General Public License (Free Software Foundation).\n";
        assert!(require_gcc_driver(ccache, "/usr/bin/cc").is_err());
        assert!(require_native_machine(&format!("{arch}-linux-gnu")).is_ok());
        assert!(require_native_machine(&format!("{arch}-redhat-linux")).is_ok());
        assert!(require_native_machine(&format!("{arch}-suse-linux")).is_ok());
        assert!(require_native_machine("riscv64-linux-gnu").is_err() || arch == "riscv64");
        assert!(require_native_machine(&format!("{arch}-w64-mingw32")).is_err());
        assert!(require_native_machine(&format!("linux-{arch}-gnu")).is_err());
        assert!(require_native_machine(&format!("{arch}-linux-gnu/../x")).is_err());
        let dirs = parse_gcc_search_dirs(
            "install: /usr/lib/gcc/x/13/\nprograms: =/usr/libexec/gcc/x/13/:/usr/libexec/gcc/x/\nlibraries: =/usr/lib/gcc/x/13/:/lib/x/\n",
        )
        .unwrap();
        assert_eq!(dirs.install, "/usr/lib/gcc/x/13/");
        assert_eq!(
            dirs.programs,
            vec!["/usr/libexec/gcc/x/13/", "/usr/libexec/gcc/x/"]
        );
        assert_eq!(dirs.libraries, vec!["/usr/lib/gcc/x/13/", "/lib/x/"]);
        assert!(parse_gcc_search_dirs("install: /usr/lib/gcc/x/13/\n").is_err());
        assert!(
            parse_gcc_search_dirs("install: relative/\nprograms: =/a/\nlibraries: =/b/\n").is_err()
        );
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

    #[cfg(unix)]
    #[test]
    fn compiler_command_runs_in_its_private_scratch_directory() {
        let scratch = private_artifact_dir().unwrap();
        let mut command = std::process::Command::new("/bin/pwd");
        configure_c_command(&mut command, &scratch);
        let result = run_bounded_preconfigured(
            &mut command,
            "C working directory test",
            C_IDENTITY_LIMITS,
            None,
            Some(C_COMPILER_MEMORY_BYTES),
        );
        let expected = scratch.canonicalize().unwrap();
        cleanup_private_dir(&scratch);
        let output = result.unwrap();
        assert!(output.status.success());
        assert_eq!(
            Path::new(String::from_utf8(output.stdout).unwrap().trim_end()),
            expected
        );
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
            #[cfg(target_os = "linux")]
            gcc: None,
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
