//! `sema` package manager — a project-local environment + Python-package bridge
//! (LANGUAGE §5.45). `sema add <pkg>` installs a PyPI package (via **uv**, the
//! fast pip; pip fallback) into `.sema/venv`, records it in `.sema/packages.txt`,
//! and points `sema.toml [python] bin` at the env — so the package is immediately
//! usable from Sema via `python.import("<pkg>")` (§5.44), classes and all.
//!
//! Full lifecycle: `add` (install), `remove` (uninstall), `list` (discovery).
//! Sema's own packages will resolve through the same manifest once the registry
//! exists; today the manifest tracks the Python side, which is what unlocks the
//! whole PyPI ecosystem from day one.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn uv() -> Option<PathBuf> {
    which("uv")
}

fn which(prog: &str) -> Option<PathBuf> {
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {prog}"))
        .output()
        .ok()?;
    if out.status.success() {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

fn env_dir() -> PathBuf {
    PathBuf::from(".sema/venv")
}

fn env_python() -> PathBuf {
    env_dir().join("bin/python3")
}

/// Create `.sema` (and nested dirs) with owner-only permissions. The runtime
/// fails closed on a group/other-accessible `.sema` (journal `secure_directory`
/// verifies mode 0o700 and never chmods over it), so the package manager must
/// never create the state directory wider than the runtime would.
fn create_private_dir_all(path: &Path) -> Result<(), String> {
    let mut cur = PathBuf::new();
    for comp in path.components() {
        cur.push(comp);
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        match b.create(&cur) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("create {}: {e}", cur.display())),
        }
    }
    Ok(())
}

/// Create the project-local env if missing. Prefers `uv venv` (fast), falls back
/// to the stdlib `venv`.
fn ensure_env() -> Result<PathBuf, String> {
    let py = env_python();
    if py.exists() {
        return Ok(py);
    }
    create_private_dir_all(Path::new(".sema"))?;
    let ok = if let Some(uv) = uv() {
        Command::new(uv)
            .args(["venv", &env_dir().to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        Command::new("python3")
            .args(["-m", "venv", &env_dir().to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    if !ok {
        return Err("failed to create .sema/venv (need uv or python3)".into());
    }
    Ok(py)
}

/// Point `sema.toml [python] bin` at the env (absolute path, robust across cwd).
fn wire_config(py: &Path) -> Result<(), String> {
    // Absolute path WITHOUT resolving symlinks — a venv's bin/python3 is a
    // symlink to the base interpreter; following it would lose the venv's
    // site-packages. The venv path is what activates the env.
    let abs = std::env::current_dir()
        .map(|d| d.join(py))
        .unwrap_or_else(|_| py.to_path_buf());
    let line = format!("bin = \"{}\"", abs.display());
    let existing = std::fs::read_to_string("sema.toml").unwrap_or_default();
    if existing.contains(&line) {
        return Ok(());
    }
    let mut out = existing.clone();
    if existing.contains("[python]") {
        // Replace an existing bin= under [python] (naive but sufficient here).
        out = existing
            .lines()
            .map(|l| {
                if l.trim_start().starts_with("bin =") && existing.contains("[python]") {
                    line.clone()
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !out.contains(&line) {
            out.push_str(&format!("\n[python]\n{line}\n"));
        }
    } else {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("[python]\n{line}\n"));
    }
    std::fs::write("sema.toml", out).map_err(|e| e.to_string())
}

fn manifest_add(pkgs: &[String]) {
    let path = ".sema/packages.txt";
    let mut set: Vec<String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|s| s.to_string())
        .collect();
    for p in pkgs {
        if !set.iter().any(|x| x == p) {
            set.push(p.clone());
        }
    }
    set.sort();
    let _ = std::fs::write(path, set.join("\n") + "\n");
}

fn manifest_remove(pkgs: &[String]) {
    let path = ".sema/packages.txt";
    let set: Vec<String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !pkgs.iter().any(|p| p == l))
        .map(|s| s.to_string())
        .collect();
    let _ = std::fs::write(path, set.join("\n") + "\n");
}

fn pip_install(py: &Path, pkgs: &[String]) -> bool {
    let py_s = py.to_string_lossy().to_string();
    if let Some(uv) = uv() {
        let mut a = vec![
            "pip".to_string(),
            "install".to_string(),
            "--python".to_string(),
            py_s.clone(),
        ];
        a.extend(pkgs.iter().cloned());
        Command::new(uv)
            .args(&a)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        Command::new(py)
            .args(["-m", "pip", "install"])
            .args(pkgs)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

/// Hard bounds on a native-package install (bounded execution, §W7): a package
/// copy may not exceed the byte budget (`SEMA_PKG_MAX_BYTES` overrides the
/// 64 MiB default), the entry count, or the directory depth — and it fails
/// closed, never leaving a partial install behind.
const PKG_MAX_BYTES_DEFAULT: u64 = 64 * 1024 * 1024;
const PKG_MAX_ENTRIES: u64 = 4096;
const PKG_MAX_DEPTH: u32 = 32;

fn pkg_max_bytes() -> u64 {
    std::env::var("SEMA_PKG_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(PKG_MAX_BYTES_DEFAULT)
}

/// A package name becomes the install directory under `.sema/packages/`, so it
/// MUST be a single plain path component. Anything else (`../x`, `a/b`, an
/// absolute path, empty) is a path-escape attempt and fails closed — note
/// `Path::join` with an absolute right-hand side *replaces* the base entirely.
fn validate_pkg_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "invalid package name '{name}': must be 1-100 chars of [A-Za-z0-9_-] (a single path component)"
        ))
    }
}

/// Remaining copy allowance; decremented as the package tree is walked.
struct CopyBudget {
    bytes_left: u64,
    entries_left: u64,
}

/// Install a Sema-native package (a dir with `sema-pkg.toml` + `src/*.sema`) from
/// a local path or a `git+<url>` source into `.sema/packages/<name>` (§5.46).
fn add_sema_package(src: &str) -> Result<String, String> {
    create_private_dir_all(Path::new(".sema/packages"))?;
    // Materialize the source into a dir we can read the manifest from.
    let clone = PathBuf::from(".sema/packages/.staging");
    let staged: PathBuf = if let Some(url) = src.strip_prefix("git+") {
        let _ = std::fs::remove_dir_all(&clone);
        let ok = Command::new("git")
            .args(["clone", "--depth", "1", url, &clone.to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return Err(format!("git clone {url} failed"));
        }
        clone.clone()
    } else {
        PathBuf::from(src)
    };
    let result = install_staged(&staged);
    if staged == clone {
        let _ = std::fs::remove_dir_all(&clone);
    }
    result
}

/// Validate and copy a materialized package source into `.sema/packages/<name>`.
/// The bounded copy lands in a stage directory first and only then replaces the
/// destination, so a failed or oversized install never destroys a previously
/// installed version (upgrade keeps working state; rollback is re-adding the
/// old source).
fn install_staged(staged: &Path) -> Result<String, String> {
    let manifest = staged.join("sema-pkg.toml");
    let text = match std::fs::read_to_string(&manifest) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "not a Sema package (no sema-pkg.toml in {})",
                staged.display()
            ))
        }
        Err(e) => {
            return Err(format!(
                "unreadable sema-pkg.toml in {}: {e}",
                staged.display()
            ))
        }
    };
    let name = toml_value(&text, "name").ok_or("sema-pkg.toml missing name")?;
    validate_pkg_name(&name)?;
    let stage = PathBuf::from(".sema/packages").join(format!(".stage-{name}"));
    let _ = std::fs::remove_dir_all(&stage);
    let mut budget = CopyBudget {
        bytes_left: pkg_max_bytes(),
        entries_left: PKG_MAX_ENTRIES,
    };
    if let Err(e) = copy_dir_bounded(staged, &stage, 0, &mut budget) {
        // Fail closed: no partial install, and the previous version stays.
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    // Swap with a same-directory backup rename so even a failed final rename
    // cannot lose the previously installed version: dest → .old, stage → dest,
    // drop .old; on failure the backup is renamed back.
    let dest = PathBuf::from(".sema/packages").join(&name);
    let backup = PathBuf::from(".sema/packages").join(format!(".old-{name}"));
    let _ = std::fs::remove_dir_all(&backup);
    let had_previous = dest.exists();
    if had_previous {
        if let Err(e) = std::fs::rename(&dest, &backup) {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(format!("install {}: cannot set aside the previous version: {e}", dest.display()));
        }
    }
    if let Err(e) = std::fs::rename(&stage, &dest) {
        let _ = std::fs::remove_dir_all(&stage);
        if had_previous {
            let _ = std::fs::rename(&backup, &dest);
        }
        return Err(format!("install {}: {e}", dest.display()));
    }
    let _ = std::fs::remove_dir_all(&backup);
    Ok(name)
}

/// Minimal `key = "value"` extractor for a flat TOML section.
fn toml_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix(key) {
            if let Some(v) = rest.trim_start().strip_prefix('=') {
                return Some(v.trim().trim_matches('"').trim_matches('\'').to_string());
            }
        }
    }
    None
}

/// Depth-, entry-, and byte-bounded recursive copy. Symlinks are REJECTED, not
/// dereferenced — following one would let a package smuggle content from
/// outside its source tree into the install (the loader likewise forbids
/// installed-package symlinks). Anything that is neither a regular file nor a
/// directory (device, socket, fifo — an unbounded read risk) is a typed error.
fn copy_dir_bounded(
    from: &Path,
    to: &Path,
    depth: u32,
    budget: &mut CopyBudget,
) -> Result<(), String> {
    if depth > PKG_MAX_DEPTH {
        return Err(format!(
            "package tree exceeds the {PKG_MAX_DEPTH}-level depth bound at {}",
            from.display()
        ));
    }
    std::fs::create_dir_all(to).map_err(|e| format!("create {}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))?;
    for entry in entries {
        let e = entry.map_err(|e| e.to_string())?;
        let name = e.file_name();
        if name == ".git" {
            continue;
        }
        if budget.entries_left == 0 {
            return Err(format!(
                "package exceeds the {PKG_MAX_ENTRIES}-entry install bound"
            ));
        }
        budget.entries_left -= 1;
        let (s, d) = (e.path(), to.join(&name));
        // `DirEntry::file_type` does NOT follow symlinks, so the check is on
        // the entry itself, before any dereference.
        let ft = e
            .file_type()
            .map_err(|e| format!("stat {}: {e}", s.display()))?;
        if ft.is_symlink() {
            return Err(format!(
                "symlink at {} is forbidden in a package install",
                s.display()
            ));
        }
        if ft.is_dir() {
            copy_dir_bounded(&s, &d, depth + 1, budget)?;
        } else if ft.is_file() {
            let len = e
                .metadata()
                .map_err(|e| format!("stat {}: {e}", s.display()))?
                .len();
            if len > budget.bytes_left {
                return Err(format!(
                    "package exceeds the {}-byte install budget at {} ({len} bytes; set SEMA_PKG_MAX_BYTES to raise it)",
                    pkg_max_bytes(),
                    s.display()
                ));
            }
            budget.bytes_left -= len;
            std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
        } else {
            return Err(format!(
                "unsupported entry type at {} (only regular files and directories install)",
                s.display()
            ));
        }
    }
    Ok(())
}

/// Is this add-source a Sema-native package (local dir with a manifest, or git+)?
fn is_sema_source(src: &str) -> bool {
    src.starts_with("git+") || Path::new(src).join("sema-pkg.toml").exists()
}

pub fn cmd_add(args: &[String]) -> ExitCode {
    let sources: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    if sources.is_empty() {
        eprintln!("usage: sema add <pypi-package | path-to-sema-package | git+url>...");
        return ExitCode::from(2);
    }
    // Route Sema-native packages (path/git) vs PyPI packages.
    let (sema_srcs, pkgs): (Vec<String>, Vec<String>) =
        sources.into_iter().partition(|s| is_sema_source(s));
    let mut added_any = false;
    for src in &sema_srcs {
        match add_sema_package(src) {
            Ok(name) => {
                println!("[sema] added Sema package '{name}' → .sema/packages/{name}");
                manifest_add(&[format!("sema:{name}")]);
                added_any = true;
            }
            Err(e) => {
                eprintln!("sema add: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    if pkgs.is_empty() {
        return if added_any {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(2)
        };
    }
    let py = match ensure_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("sema add: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "[sema] installing: {} (via {})",
        pkgs.join(", "),
        if uv().is_some() { "uv" } else { "pip" }
    );
    if !pip_install(&py, &pkgs) {
        eprintln!("sema add: install failed");
        return ExitCode::FAILURE;
    }
    manifest_add(&pkgs);
    if let Err(e) = wire_config(&py) {
        eprintln!("sema add: wrote packages but failed to update sema.toml: {e}");
    }
    println!(
        "[sema] added {}. Use from Sema: `import python`; `x = python.import(\"{}\")`",
        pkgs.join(", "),
        pkgs[0]
    );
    ExitCode::SUCCESS
}

pub fn cmd_remove(args: &[String]) -> ExitCode {
    let pkgs: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    if pkgs.is_empty() {
        eprintln!("usage: sema remove <package>...");
        return ExitCode::from(2);
    }
    // Route native Sema packages (an installed dir or a `sema:<name>` manifest
    // entry) vs Python packages. Names are validated BEFORE any filesystem
    // probe so `sema remove ../x` can never reach outside `.sema/packages/`.
    let manifest = std::fs::read_to_string(".sema/packages.txt").unwrap_or_default();
    let (native, py_pkgs): (Vec<String>, Vec<String>) = pkgs.into_iter().partition(|p| {
        validate_pkg_name(p).is_ok()
            && (Path::new(".sema/packages").join(p).is_dir()
                || manifest.lines().any(|l| l == format!("sema:{p}")))
    });
    let mut failed = false;
    for name in &native {
        let dir = Path::new(".sema/packages").join(name);
        if dir.is_dir() {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                eprintln!("sema remove: {}: {e}", dir.display());
                failed = true;
                continue;
            }
        }
        manifest_remove(&[format!("sema:{name}")]);
        println!("[sema] removed Sema package '{name}'");
    }
    if !py_pkgs.is_empty() {
        let py = env_python();
        if !py.exists() {
            eprintln!(
                "sema remove: {}: not installed (no .sema/venv and no .sema/packages entry)",
                py_pkgs.join(", ")
            );
            return ExitCode::FAILURE;
        }
        let ok = if let Some(uv) = uv() {
            let mut a = vec![
                "pip".to_string(),
                "uninstall".to_string(),
                "--python".to_string(),
                py.to_string_lossy().to_string(),
            ];
            a.extend(py_pkgs.iter().cloned());
            Command::new(uv)
                .args(&a)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            Command::new(&py)
                .args(["-m", "pip", "uninstall", "-y"])
                .args(&py_pkgs)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        manifest_remove(&py_pkgs);
        if ok {
            println!("[sema] removed {}", py_pkgs.join(", "));
        } else {
            failed = true;
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

pub fn cmd_list(_args: &[String]) -> ExitCode {
    let manifest = std::fs::read_to_string(".sema/packages.txt").unwrap_or_default();
    let declared: Vec<&str> = manifest.lines().filter(|l| !l.trim().is_empty()).collect();
    println!("[sema] declared packages ({}):", declared.len());
    for p in &declared {
        println!("  - {p}");
    }
    let py = env_python();
    if py.exists() {
        println!("[sema] installed in .sema/venv:");
        let _ = if let Some(uv) = uv() {
            Command::new(uv)
                .args(["pip", "list", "--python", &py.to_string_lossy()])
                .status()
        } else {
            Command::new(&py).args(["-m", "pip", "list"]).status()
        };
    }
    ExitCode::SUCCESS
}
