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

/// Create the project-local env if missing. Prefers `uv venv` (fast), falls back
/// to the stdlib `venv`.
fn ensure_env() -> Result<PathBuf, String> {
    let py = env_python();
    if py.exists() {
        return Ok(py);
    }
    std::fs::create_dir_all(".sema").map_err(|e| e.to_string())?;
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

/// Install a Sema-native package (a dir with `sema-pkg.toml` + `src/*.sema`) from
/// a local path or a `git+<url>` source into `.sema/packages/<name>` (§5.46).
fn add_sema_package(src: &str) -> Result<String, String> {
    std::fs::create_dir_all(".sema/packages").map_err(|e| e.to_string())?;
    // Materialize the source into a temp/dest we can read the manifest from.
    let staged: PathBuf = if let Some(url) = src.strip_prefix("git+") {
        let tmp = PathBuf::from(".sema/packages/.staging");
        let _ = std::fs::remove_dir_all(&tmp);
        let ok = Command::new("git")
            .args(["clone", "--depth", "1", url, &tmp.to_string_lossy()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return Err(format!("git clone {url} failed"));
        }
        tmp
    } else {
        PathBuf::from(src)
    };
    let manifest = staged.join("sema-pkg.toml");
    let text = std::fs::read_to_string(&manifest).map_err(|_| {
        format!(
            "not a Sema package (no sema-pkg.toml in {})",
            staged.display()
        )
    })?;
    let name = toml_value(&text, "name").ok_or("sema-pkg.toml missing name")?;
    let dest = PathBuf::from(".sema/packages").join(&name);
    let _ = std::fs::remove_dir_all(&dest);
    copy_dir(&staged, &dest).map_err(|e| e.to_string())?;
    if staged.ends_with(".staging") {
        let _ = std::fs::remove_dir_all(&staged);
    }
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

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let e = entry?;
        let name = e.file_name();
        if name == ".git" {
            continue;
        }
        let (s, d) = (e.path(), to.join(&name));
        if e.file_type()?.is_dir() {
            copy_dir(&s, &d)?;
        } else {
            std::fs::copy(&s, &d)?;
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
    let py = env_python();
    if !py.exists() {
        eprintln!("sema remove: no .sema/venv");
        return ExitCode::FAILURE;
    }
    let ok = if let Some(uv) = uv() {
        let mut a = vec![
            "pip".to_string(),
            "uninstall".to_string(),
            "--python".to_string(),
            py.to_string_lossy().to_string(),
        ];
        a.extend(pkgs.iter().cloned());
        Command::new(uv)
            .args(&a)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        Command::new(&py)
            .args(["-m", "pip", "uninstall", "-y"])
            .args(&pkgs)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    manifest_remove(&pkgs);
    if ok {
        println!("[sema] removed {}", pkgs.join(", "));
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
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
