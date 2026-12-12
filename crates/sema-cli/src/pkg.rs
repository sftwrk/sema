//! `sema` package manager — a project-local environment + Python-package bridge
//! (LANGUAGE §5.45). `sema add name==version` resolves exact direct PyPI specs
//! through pinned uv/PyPI/CPython identities, validates a complete hash lock,
//! syncs wheels into a staged environment, and atomically swaps it into
//! `.sema/venv`. Local Sema-package directories remain a separate path.
//!
//! Full lifecycle: `add` (install), `remove` (uninstall), `list` (discovery).
//! Native Sema and Python package sources share one project manifest. The
//! generic Python worker avoids per-package bindings, but native extensions,
//! ABI/platform constraints, and unsupported worker values remain explicit
//! compatibility boundaries rather than a universal PyPI claim.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime};

const UV_VERSION: &str = "0.9.17";
const PYTHON_VERSION: &str = "3.12.12";
const PYPI_INDEX: &str = "https://pypi.org/simple";
const MAX_PYPI_SPECS: usize = 128;
const MAX_SPEC_BYTES: usize = 16 * 1024;
const MAX_LOCK_BYTES: usize = 4 * 1024 * 1024;
const MAX_LOCK_RECORDS: usize = 4096;
const MAX_UV_OUTPUT_BYTES: usize = 1024 * 1024;
const UV_TIMEOUT: Duration = Duration::from_secs(120);

fn uv_path() -> Result<PathBuf, String> {
    // uv is an explicitly local trusted-tool boundary for this first release:
    // capture the canonical executable target, pin its self-reported version,
    // and bind that exact path into lock metadata so PATH/symlink upgrades
    // require a deliberate re-lock instead of silently changing the resolver.
    let names: &[&str] = if cfg!(windows) {
        &["uv.exe", "uv"]
    } else {
        &["uv"]
    };
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate.canonicalize().map_err(|error| {
                    format!(
                        "PackageProvenanceError: canonicalize uv path {}: {error}",
                        candidate.display()
                    )
                });
            }
        }
    }
    Err(format!(
        "PackageProvenanceError: sema add requires uv {UV_VERSION} on PATH"
    ))
}

fn env_dir() -> PathBuf {
    PathBuf::from(".sema/venv")
}

fn python_in_env(env: &Path) -> PathBuf {
    if cfg!(windows) {
        env.join("Scripts/python.exe")
    } else {
        env.join("bin/python3")
    }
}

fn env_python() -> PathBuf {
    python_in_env(&env_dir())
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
            Ok(()) => validate_private_dir(&cur)?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => validate_private_dir(&cur)?,
            Err(e) => return Err(format!("create {}: {e}", cur.display())),
        }
    }
    Ok(())
}

fn validate_private_dir(path: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|error| {
        format!(
            "PackageProvenanceError: inspect {}: {error}",
            path.display()
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        return Err(format!(
            "PackageProvenanceError: {} must be a real private directory, not a symlink or other entry",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::fs::PermissionsExt;
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        // POSIX `geteuid` has no preconditions and only reads process identity.
        let owner = unsafe { geteuid() };
        if metadata.uid() != owner {
            return Err(format!(
                "PackageProvenanceError: {} is owned by uid {}, expected effective uid {owner}",
                path.display(),
                metadata.uid()
            ));
        }
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!(
                "PackageProvenanceError: {} has mode {mode:o}; existing Sema state directories must be owner-only",
                path.display()
            ));
        }
    }
    Ok(())
}

fn validate_existing_state() -> Result<(), String> {
    validate_optional_private_dir(Path::new(".sema"))?;
    validate_optional_private_dir(Path::new(".sema/packages"))
}

fn validate_optional_private_dir(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => validate_private_dir(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "PackageProvenanceError: inspect {}: {error}",
            path.display()
        )),
    }
}

fn ensure_unused_temp(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "PackageProvenanceError: inspect transaction path {}: {error}",
            path.display()
        )),
        Ok(_) => Err(format!(
            "PackageProvenanceError: transaction path collision at {}",
            path.display()
        )),
    }
}

fn wired_config(existing: &str, py: &Path) -> Result<String, String> {
    let abs = std::env::current_dir()
        .map_err(|error| format!("PackageProvenanceError: current directory: {error}"))?
        .join(py);
    let path = abs
        .to_str()
        .ok_or_else(|| "PackageProvenanceError: Python path is not UTF-8".to_string())?;
    let line = format!("bin = {}", toml_basic_string(path));
    let mut output = Vec::new();
    let mut in_python = false;
    let mut saw_python = false;
    let mut wrote_bin = false;
    for source in existing.lines() {
        let trimmed = source.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_python && !wrote_bin {
                output.push(line.clone());
                wrote_bin = true;
            }
            let next_python = trimmed == "[python]";
            if next_python && saw_python {
                return Err("PackageProvenanceError: duplicate [python] section".into());
            }
            in_python = next_python;
            saw_python |= in_python;
        }
        if in_python && trimmed.starts_with("bin") && trimmed[3..].trim_start().starts_with('=') {
            if !wrote_bin {
                output.push(line.clone());
                wrote_bin = true;
            }
        } else {
            output.push(source.to_string());
        }
    }
    if in_python && !wrote_bin {
        output.push(line.clone());
    } else if !saw_python {
        if !output.is_empty() {
            output.push(String::new());
        }
        output.extend(["[python]".into(), line]);
    }
    Ok(output.join("\n") + "\n")
}

fn toml_basic_string(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '"' => output.push_str("\\\""),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => {
                output.push_str(&format!("\\u{:04X}", character as u32));
            }
            character => output.push(character),
        }
    }
    output.push('"');
    output
}

fn read_limited(mut pipe: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let _ = pipe
        .by_ref()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes);
    let exceeded = bytes.len() > limit;
    bytes.truncate(limit);
    (bytes, exceeded)
}

fn read_file_limited(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| format!("PackageProvenanceError: read {}: {error}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "PackageProvenanceError: read {}: expected a regular file",
            path.display()
        ));
    }
    let file = std::fs::File::open(path)
        .map_err(|error| format!("PackageProvenanceError: read {}: {error}", path.display()))?;
    let (bytes, exceeded) = read_limited(file, limit);
    if exceeded {
        return Err(format!(
            "PackageProvenanceError: {} exceeds the {limit}-byte limit",
            path.display()
        ));
    }
    Ok(bytes)
}

fn run_package_tool(tool: &Path, args: &[String], timeout: Duration) -> Result<String, String> {
    let mut command = Command::new(tool);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "UV_CONFIG_FILE",
        "UV_INDEX",
        "UV_INDEX_URL",
        "UV_EXTRA_INDEX_URL",
        "UV_DEFAULT_INDEX",
        "UV_FIND_LINKS",
        "UV_NO_INDEX",
        "UV_PYTHON_INSTALL_MIRROR",
        "UV_PYPY_INSTALL_MIRROR",
        "UV_PYTHON_INSTALL_DIR",
        "UV_PYTHON",
        "UV_CACHE_DIR",
        "UV_INSECURE_HOST",
        "UV_ALLOW_INSECURE_HOST",
        "UV_CONSTRAINT",
        "UV_BUILD_CONSTRAINT",
        "UV_OVERRIDE",
        "UV_EXCLUDE_NEWER",
        "UV_KEYRING_PROVIDER",
        "UV_INDEX_STRATEGY",
        "UV_OFFLINE",
        "UV_NO_BUILD",
        "UV_NO_BINARY",
        "UV_ONLY_BINARY",
        "UV_PYTHON_PREFERENCE",
        "UV_PYTHON_DOWNLOADS",
        "UV_SYSTEM_PYTHON",
        "UV_PRERELEASE",
        "UV_RESOLUTION",
        "UV_FORK_STRATEGY",
        "PIP_CONFIG_FILE",
        "PIP_INDEX_URL",
        "PIP_EXTRA_INDEX_URL",
        "PIP_FIND_LINKS",
        "PIP_NO_INDEX",
        "PIP_CONSTRAINT",
        "PIP_TRUSTED_HOST",
        "PIP_KEYRING_PROVIDER",
    ] {
        command.env_remove(key);
    }
    command
        .env("UV_NO_CONFIG", "1")
        .env("UV_DEFAULT_INDEX", PYPI_INDEX);
    let mut child = command
        .spawn()
        .map_err(|error| format!("PackageProvenanceError: start package tool: {error}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("PackageProvenanceError: package tool output was not piped".into());
    };
    let stdout_reader = std::thread::spawn(move || read_limited(stdout, MAX_UV_OUTPUT_BYTES));
    let stderr_reader = std::thread::spawn(move || read_limited(stderr, MAX_UV_OUTPUT_BYTES));
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("PackageProvenanceError: wait for package tool: {error}"))?
        {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "PackageProvenanceError: package tool exceeded the {}-second deadline",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let (stdout, stdout_exceeded) = stdout_reader
        .join()
        .map_err(|_| "PackageProvenanceError: package-tool stdout reader panicked".to_string())?;
    let (stderr, stderr_exceeded) = stderr_reader
        .join()
        .map_err(|_| "PackageProvenanceError: package-tool stderr reader panicked".to_string())?;
    if stdout_exceeded || stderr_exceeded {
        return Err(format!(
            "PackageProvenanceError: package-tool output exceeds the {MAX_UV_OUTPUT_BYTES}-byte limit"
        ));
    }
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    if !status.success() {
        return Err(format!(
            "PackageProvenanceError: package tool failed with {}: {}",
            status
                .code()
                .map_or_else(|| "signal".into(), |code| code.to_string()),
            stderr.trim()
        ));
    }
    Ok(if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    })
}

fn require_uv() -> Result<PathBuf, String> {
    let uv = uv_path()?;
    let version = run_package_tool(&uv, &["--version".into()], Duration::from_secs(5))?;
    if !is_pinned_uv_version(version.trim()) {
        return Err(format!(
            "PackageProvenanceError: required uv {UV_VERSION}, got {:?}",
            version.trim()
        ));
    }
    Ok(uv)
}

/// `uv --version` prints `uv X.Y.Z`, and release builds append a
/// parenthesized build tag (`uv 0.9.17 (2b5d65e61 2025-12-09)`). The pinned
/// version token must match exactly; only that optional tag may follow.
fn is_pinned_uv_version(output: &str) -> bool {
    let Some(rest) = output.strip_prefix(&format!("uv {UV_VERSION}")) else {
        return false;
    };
    rest.is_empty() || (rest.starts_with(" (") && rest.ends_with(')') && !rest.contains('\n'))
}

fn lock_metadata(uv: &Path) -> Result<String, String> {
    let uv = uv
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        .ok_or_else(|| "PackageProvenanceError: uv path is not portable UTF-8".to_string())?;
    Ok(format!(
        "schema=1\nuv={UV_VERSION}\nuv_path={uv}\npython={PYTHON_VERSION}\nindex={PYPI_INDEX}\n"
    ))
}

fn validate_locked_tool(uv: &Path) -> Result<(), String> {
    let lock_exists = Path::new(".sema/packages.lock").exists();
    let metadata_exists = Path::new(".sema/packages.lock.meta").exists();
    if !lock_exists && !metadata_exists {
        return Ok(());
    }
    if lock_exists != metadata_exists {
        return Err("PackageProvenanceError: package lock metadata is incomplete".into());
    }
    let actual = String::from_utf8(read_file_limited(
        Path::new(".sema/packages.lock.meta"),
        4096,
    )?)
    .map_err(|_| "PackageProvenanceError: package lock metadata is not UTF-8".to_string())?;
    let expected = lock_metadata(uv)?;
    if actual != expected {
        return Err(format!(
            "PackageProvenanceError: package tool/interpreter/index metadata drifted; expected {:?}, found {:?}",
            expected.trim(),
            actual.trim()
        ));
    }
    Ok(())
}

fn normalize_name(name: &str) -> String {
    let mut normalized = String::new();
    let mut separator = false;
    for character in name.chars() {
        if matches!(character, '-' | '_' | '.') {
            if !separator {
                normalized.push('-');
            }
            separator = true;
        } else {
            normalized.push(character.to_ascii_lowercase());
            separator = false;
        }
    }
    normalized
}

fn distribution_name(name: &str) -> Result<String, String> {
    let valid = !name.is_empty()
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name.as_bytes()[name.len() - 1].is_ascii_alphanumeric();
    if valid {
        Ok(normalize_name(name))
    } else {
        Err(format!(
            "PackageProvenanceError: invalid distribution name {name:?}"
        ))
    }
}

fn exact_pypi_spec(spec: &str) -> Result<(String, String), String> {
    if spec.len() > 256 || spec.chars().any(char::is_whitespace) {
        return Err(format!(
            "PackageProvenanceError: invalid package spec {spec:?}"
        ));
    }
    let Some((name, version)) = spec.split_once("==") else {
        return Err(format!(
            "PackageProvenanceError: {spec:?} must be an exact direct PyPI spec `name==version`"
        ));
    };
    let normalized = distribution_name(name)?;
    let valid_version = !version.is_empty()
        && !version.contains("==")
        && version.as_bytes()[0].is_ascii_alphanumeric()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '!'));
    if !valid_version {
        return Err(format!(
            "PackageProvenanceError: {spec:?} is not a supported exact direct PyPI spec"
        ));
    }
    Ok((normalized, format!("{name}=={version}")))
}

fn temp_path(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    PathBuf::from(format!(".sema/.{label}-{}-{nonce}", std::process::id()))
}

fn current_manifest() -> Result<(Vec<String>, BTreeMap<String, String>), String> {
    validate_existing_state()?;
    let manifest = match read_file_limited(Path::new(".sema/packages.txt"), MAX_SPEC_BYTES) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| "PackageProvenanceError: package manifest is not UTF-8".to_string())?,
        Err(_) if !Path::new(".sema/packages.txt").exists() => String::new(),
        Err(error) => return Err(error),
    };
    let mut native = Vec::new();
    let mut specs = BTreeMap::new();
    for line in manifest.lines().filter(|line| !line.is_empty()) {
        if line.starts_with("sema:") {
            native.push(line.to_string());
        } else {
            let (name, spec) = exact_pypi_spec(line)?;
            specs.insert(name, spec);
        }
    }
    Ok((native, specs))
}

fn manifest_text(mut native: Vec<String>, specs: &BTreeMap<String, String>) -> String {
    native.extend(specs.values().cloned());
    native.sort();
    native.join("\n") + "\n"
}

fn direct_specs(new_specs: &[String]) -> Result<(Vec<String>, String), String> {
    if new_specs.len() > MAX_PYPI_SPECS
        || new_specs.iter().map(String::len).sum::<usize>() > MAX_SPEC_BYTES
    {
        return Err("PackageProvenanceError: package request exceeds the spec bound".into());
    }
    let (native, mut specs) = current_manifest()?;
    for spec in new_specs {
        let (name, spec) = exact_pypi_spec(spec)?;
        specs.insert(name, spec);
    }
    if specs.len() > MAX_PYPI_SPECS {
        return Err("PackageProvenanceError: package manifest exceeds the spec bound".into());
    }
    let manifest = manifest_text(native, &specs);
    Ok((specs.into_values().collect(), manifest))
}

fn validate_hash_lock(path: &Path, direct: &[String]) -> Result<(), String> {
    let bytes = read_file_limited(path, MAX_LOCK_BYTES)?;
    if bytes.is_empty() {
        return Err(format!(
            "PackageProvenanceError: lock must be 1..={MAX_LOCK_BYTES} bytes"
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "PackageProvenanceError: lock is not UTF-8".to_string())?;
    let mut record = String::new();
    let mut names = BTreeSet::new();
    let mut records = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if (record.is_empty() && line.starts_with("--"))
            || line.contains("://")
            || line.contains(" @ ")
        {
            return Err("PackageProvenanceError: lock contains a source or option override".into());
        }
        let continued = line.ends_with('\\');
        if !record.is_empty() {
            record.push(' ');
        }
        record.push_str(line.trim_end_matches('\\').trim_end());
        if continued {
            continue;
        }
        let fields = record.split_ascii_whitespace().collect::<Vec<_>>();
        let (name, _) = exact_pypi_spec(fields.first().copied().unwrap_or_default())?;
        if fields.len() < 2
            || fields[1..].iter().any(|field| {
                field.strip_prefix("--hash=sha256:").is_none_or(|hash| {
                    hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                })
            })
        {
            return Err(format!(
                "PackageProvenanceError: lock record for {name} lacks complete sha256 hashes"
            ));
        }
        if !names.insert(name) {
            return Err("PackageProvenanceError: lock contains a duplicate distribution".into());
        }
        records += 1;
        if records > MAX_LOCK_RECORDS {
            return Err("PackageProvenanceError: lock exceeds the record bound".into());
        }
        record.clear();
    }
    if !record.is_empty() {
        return Err("PackageProvenanceError: truncated lock continuation".into());
    }
    for spec in direct {
        let (name, _) = exact_pypi_spec(spec)?;
        if !names.contains(&name) {
            return Err(format!(
                "PackageProvenanceError: lock omits direct requirement {name}"
            ));
        }
    }
    Ok(())
}

fn remove_path(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn commit_package_state(stages: &[PathBuf], destinations: &[PathBuf]) -> Result<(), String> {
    commit_optional_state(
        &stages.iter().cloned().map(Some).collect::<Vec<_>>(),
        destinations,
    )
}

fn commit_optional_state(
    stages: &[Option<PathBuf>],
    destinations: &[PathBuf],
) -> Result<(), String> {
    if stages.len() != destinations.len() {
        return Err("PackageProvenanceError: invalid package transaction shape".into());
    }
    let backups = destinations
        .iter()
        .enumerate()
        .map(|(index, _)| temp_path(&format!("package-backup-{index}")))
        .collect::<Vec<_>>();
    for backup in &backups {
        ensure_unused_temp(backup)?;
    }
    let mut set_aside = 0usize;
    for (destination, backup) in destinations.iter().zip(&backups) {
        if destination.exists() {
            if let Err(error) = std::fs::rename(destination, backup) {
                for index in (0..set_aside).rev() {
                    if backups[index].exists() {
                        let _ = std::fs::rename(&backups[index], &destinations[index]);
                    }
                }
                return Err(format!(
                    "PackageProvenanceError: cannot stage previous {}: {error}",
                    destination.display()
                ));
            }
        }
        set_aside += 1;
    }
    for (index, (stage, destination)) in stages.iter().zip(destinations).enumerate() {
        let Some(stage) = stage else {
            continue;
        };
        if let Err(error) = std::fs::rename(stage, destination) {
            for installed in destinations.iter().take(index) {
                remove_path(installed);
            }
            for (backup, destination) in backups.iter().zip(destinations) {
                if backup.exists() {
                    let _ = std::fs::rename(backup, destination);
                }
            }
            return Err(format!(
                "PackageProvenanceError: commit {}: {error}",
                destination.display()
            ));
        }
    }
    for backup in backups {
        remove_path(&backup);
    }
    Ok(())
}

fn install_locked_pypi(pkgs: &[String]) -> Result<PathBuf, String> {
    let (direct, manifest) = direct_specs(pkgs)?;
    install_locked_state(direct, manifest)
}

fn install_locked_state(direct: Vec<String>, manifest: String) -> Result<PathBuf, String> {
    let uv = require_uv()?;
    validate_locked_tool(&uv)?;
    let existing_config = match read_file_limited(Path::new("sema.toml"), 1024 * 1024) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| "PackageProvenanceError: sema.toml is not UTF-8".to_string())?,
        Err(_) if !Path::new("sema.toml").exists() => String::new(),
        Err(error) => return Err(error),
    };
    let config = wired_config(&existing_config, &env_python())?;
    create_private_dir_all(Path::new(".sema"))?;
    let input = temp_path("packages-input");
    let lock = temp_path("packages-lock");
    let lock_meta = temp_path("packages-lock-meta");
    let manifest_stage = temp_path("packages-manifest");
    let config_stage = temp_path("sema-toml");
    let venv_stage = temp_path("venv");
    for path in [
        &input,
        &lock,
        &lock_meta,
        &manifest_stage,
        &config_stage,
        &venv_stage,
    ] {
        ensure_unused_temp(path)?;
    }
    let cleanup = || {
        for path in [
            &input,
            &lock,
            &lock_meta,
            &manifest_stage,
            &config_stage,
            &venv_stage,
        ] {
            remove_path(path);
        }
    };
    if let Err(error) = std::fs::write(&input, direct.join("\n") + "\n") {
        cleanup();
        return Err(format!(
            "PackageProvenanceError: write resolver input: {error}"
        ));
    }
    let compile = vec![
        "--no-config".into(),
        "pip".into(),
        "compile".into(),
        "--generate-hashes".into(),
        "--only-binary".into(),
        ":all:".into(),
        "--python-version".into(),
        PYTHON_VERSION.into(),
        "--default-index".into(),
        PYPI_INDEX.into(),
        "--output-file".into(),
        lock.to_string_lossy().into_owned(),
        input.to_string_lossy().into_owned(),
    ];
    let resolve = if direct.is_empty() {
        std::fs::write(&lock, "# sema empty hash lock\n")
            .map_err(|error| format!("PackageProvenanceError: write empty lock: {error}"))
    } else {
        run_package_tool(&uv, &compile, UV_TIMEOUT).map(|_| ())
    };
    if let Err(error) = resolve.and_then(|_| validate_hash_lock(&lock, &direct)) {
        cleanup();
        return Err(error);
    }
    let install_python = vec![
        "--no-config".into(),
        "python".into(),
        "install".into(),
        PYTHON_VERSION.into(),
    ];
    let create_venv = vec![
        "--no-config".into(),
        "venv".into(),
        "--python".into(),
        PYTHON_VERSION.into(),
        venv_stage.to_string_lossy().into_owned(),
    ];
    if let Err(error) = run_package_tool(&uv, &install_python, UV_TIMEOUT)
        .and_then(|_| run_package_tool(&uv, &create_venv, UV_TIMEOUT))
    {
        cleanup();
        return Err(error);
    }
    let staged_python = python_in_env(&venv_stage);
    let version = match run_package_tool(
        &staged_python,
        &["--version".into()],
        Duration::from_secs(5),
    ) {
        Ok(version) => version,
        Err(error) => {
            cleanup();
            return Err(error);
        }
    };
    if version.trim() != format!("Python {PYTHON_VERSION}") {
        cleanup();
        return Err(format!(
            "PackageProvenanceError: required CPython {PYTHON_VERSION}, got {:?}",
            version.trim()
        ));
    }
    let sync = vec![
        "--no-config".into(),
        "pip".into(),
        "sync".into(),
        "--python".into(),
        staged_python.to_string_lossy().into_owned(),
        "--require-hashes".into(),
        "--only-binary".into(),
        ":all:".into(),
        "--default-index".into(),
        PYPI_INDEX.into(),
        lock.to_string_lossy().into_owned(),
    ];
    if let Err(error) = run_package_tool(&uv, &sync, UV_TIMEOUT) {
        cleanup();
        return Err(error);
    }
    let metadata_result = lock_metadata(&uv)
        .and_then(|metadata| {
            std::fs::write(&lock_meta, metadata).map_err(|error| error.to_string())
        })
        .and_then(|_| std::fs::write(&manifest_stage, manifest).map_err(|error| error.to_string()))
        .and_then(|_| std::fs::write(&config_stage, config).map_err(|error| error.to_string()));
    if let Err(error) = metadata_result {
        cleanup();
        return Err(format!(
            "PackageProvenanceError: write package metadata: {error}"
        ));
    }
    let stages = [venv_stage, lock, lock_meta, manifest_stage, config_stage];
    let destinations = [
        env_dir(),
        PathBuf::from(".sema/packages.lock"),
        PathBuf::from(".sema/packages.lock.meta"),
        PathBuf::from(".sema/packages.txt"),
        PathBuf::from("sema.toml"),
    ];
    let result = commit_package_state(&stages, &destinations);
    for stage in &stages {
        remove_path(stage);
    }
    remove_path(&input);
    result?;
    Ok(env_python())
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
fn native_package_identity(name: &str) -> Result<String, String> {
    validate_pkg_name(name)?;
    Ok(name.replace('-', "_"))
}

/// Remaining copy allowance; decremented as the package tree is walked.
struct CopyBudget {
    bytes_left: u64,
    entries_left: u64,
}

/// Install a Sema-native package directory with `sema-pkg.toml` + `src/*.sema`.
/// VCS sources stay rejected until commit and content verification are defined.
fn add_sema_package(src: &str) -> Result<String, String> {
    if src.starts_with("git+") {
        return Err(
            "PackageProvenanceError: git+ packages are disabled until immutable commit and content verification exist"
                .into(),
        );
    }
    create_private_dir_all(Path::new(".sema/packages"))?;
    let (name, stage) = stage_native_package(Path::new(src))?;
    let (mut native, specs) = match current_manifest() {
        Ok(manifest) => manifest,
        Err(error) => {
            remove_path(&stage);
            return Err(error);
        }
    };
    let entry = format!("sema:{name}");
    if !native.contains(&entry) {
        native.push(entry);
    }
    let manifest_stage = temp_path("native-manifest");
    if let Err(error) = ensure_unused_temp(&manifest_stage) {
        remove_path(&stage);
        return Err(error);
    }
    if let Err(error) = std::fs::write(&manifest_stage, manifest_text(native, &specs)) {
        remove_path(&stage);
        return Err(format!("write native package manifest: {error}"));
    }
    let destinations = [
        PathBuf::from(".sema/packages").join(&name),
        PathBuf::from(".sema/packages.txt"),
    ];
    let result = commit_package_state(&[stage.clone(), manifest_stage.clone()], &destinations);
    remove_path(&stage);
    remove_path(&manifest_stage);
    result.map(|_| name)
}

/// Validate and copy a materialized package source into `.sema/packages/<name>`.
/// The bounded copy lands in a stage directory first and only then replaces the
/// destination, so a failed or oversized install never destroys a previously
/// installed version (upgrade keeps working state; rollback is re-adding the
/// old source).
fn stage_native_package(staged: &Path) -> Result<(String, PathBuf), String> {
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
    let declared_name = toml_value(&text, "name").ok_or("sema-pkg.toml missing name")?;
    let name = native_package_identity(&declared_name)?;
    let source = std::fs::canonicalize(staged)
        .map_err(|error| format!("canonicalize package source {}: {error}", staged.display()))?;
    let state = std::fs::canonicalize(".sema")
        .map_err(|error| format!("canonicalize package state .sema: {error}"))?;
    if state.starts_with(&source) {
        return Err(format!(
            "PackageProvenanceError: package source {} contains the transaction state directory {}; stage the package outside the consuming project",
            source.display(),
            state.display()
        ));
    }
    let stage = temp_path(&format!("native-{name}"));
    ensure_unused_temp(&stage)?;
    let mut budget = CopyBudget {
        bytes_left: pkg_max_bytes(),
        entries_left: PKG_MAX_ENTRIES,
    };
    if let Err(e) = copy_dir_bounded(staged, &stage, 0, &mut budget) {
        // Fail closed: no partial install, and the previous version stays.
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    Ok((name, stage))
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

/// Is this add-source a local Sema-native package directory?
fn is_sema_source(src: &str) -> bool {
    Path::new(src).join("sema-pkg.toml").exists()
}

pub fn cmd_add(args: &[String]) -> ExitCode {
    let sources = args.to_vec();
    if sources.is_empty() {
        eprintln!("usage: sema add <name==version | path-to-local-sema-package>...");
        return ExitCode::from(2);
    }
    for source in &sources {
        let result = if source.starts_with("git+") {
            Err("PackageProvenanceError: git+ packages are disabled until immutable commit and content verification exist".to_string())
        } else if is_sema_source(source) {
            Ok(())
        } else {
            exact_pypi_spec(source).map(|_| ())
        };
        if let Err(error) = result {
            eprintln!("sema add: {error}");
            return ExitCode::FAILURE;
        }
    }
    // Route Sema-native packages (path/git) vs PyPI packages.
    let (sema_srcs, pkgs): (Vec<String>, Vec<String>) =
        sources.into_iter().partition(|s| is_sema_source(s));
    if !sema_srcs.is_empty() && !pkgs.is_empty() {
        eprintln!(
            "sema add: PackageProvenanceError: local Sema and PyPI packages must be added in separate transactions"
        );
        return ExitCode::FAILURE;
    }
    if sema_srcs.len() > 1 {
        eprintln!(
            "sema add: PackageProvenanceError: add local Sema packages one transaction at a time"
        );
        return ExitCode::FAILURE;
    }
    let mut added_any = false;
    for src in &sema_srcs {
        match add_sema_package(src) {
            Ok(name) => {
                println!("[sema] added Sema package '{name}' → .sema/packages/{name}");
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
    match install_locked_pypi(&pkgs) {
        Ok(_) => {}
        Err(e) => {
            eprintln!("sema add: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "[sema] installing locked wheels: {} (via uv {UV_VERSION}, CPython {PYTHON_VERSION})",
        pkgs.join(", ")
    );
    println!(
        "[sema] added {}. Import the distribution's declared Python module through `python.import(...)`",
        pkgs.join(", ")
    );
    ExitCode::SUCCESS
}

pub fn cmd_remove(args: &[String]) -> ExitCode {
    if args.is_empty() {
        eprintln!("usage: sema remove <package>...");
        return ExitCode::from(2);
    }
    let (native_manifest, mut specs) = match current_manifest() {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("sema remove: {error}");
            return ExitCode::FAILURE;
        }
    };
    let native_names = native_manifest
        .iter()
        .filter_map(|entry| entry.strip_prefix("sema:"))
        .collect::<BTreeSet<_>>();
    let mut native = Vec::new();
    let mut python = Vec::new();
    for name in args {
        let native_identity = native_package_identity(name).ok();
        if let Some(identity) =
            native_identity.filter(|identity| native_names.contains(identity.as_str()))
        {
            native.push(identity);
            continue;
        }
        let normalized = match distribution_name(name) {
            Ok(name) => name,
            Err(error) => {
                eprintln!("sema remove: {error}");
                return ExitCode::FAILURE;
            }
        };
        if !specs.contains_key(&normalized) {
            eprintln!("sema remove: {name}: not installed");
            return ExitCode::FAILURE;
        }
        python.push((name.clone(), normalized));
    }
    if !native.is_empty() && !python.is_empty() {
        eprintln!("sema remove: PackageProvenanceError: local Sema and PyPI packages must be removed in separate transactions");
        return ExitCode::FAILURE;
    }
    if native.len() > 1 {
        eprintln!(
            "sema remove: PackageProvenanceError: remove local Sema packages one transaction at a time"
        );
        return ExitCode::FAILURE;
    }
    for name in &native {
        let dir = Path::new(".sema/packages").join(name);
        let remaining = native_manifest
            .iter()
            .filter(|entry| *entry != &format!("sema:{name}"))
            .cloned()
            .collect();
        let manifest_stage = temp_path("native-remove-manifest");
        if let Err(error) = ensure_unused_temp(&manifest_stage) {
            eprintln!("sema remove: {error}");
            return ExitCode::FAILURE;
        }
        if let Err(error) = std::fs::write(&manifest_stage, manifest_text(remaining, &specs)) {
            eprintln!("sema remove: write native package manifest: {error}");
            return ExitCode::FAILURE;
        }
        let result = commit_optional_state(
            &[None, Some(manifest_stage.clone())],
            &[dir, PathBuf::from(".sema/packages.txt")],
        );
        remove_path(&manifest_stage);
        if let Err(error) = result {
            eprintln!("sema remove: {error}");
            return ExitCode::FAILURE;
        }
        println!("[sema] removed Sema package '{name}'");
    }
    if !python.is_empty() {
        for (_, name) in &python {
            specs.remove(name);
        }
        let direct = specs.values().cloned().collect();
        let manifest = manifest_text(native_manifest, &specs);
        if let Err(error) = install_locked_state(direct, manifest) {
            eprintln!("sema remove: {error}");
            return ExitCode::FAILURE;
        }
        println!(
            "[sema] removed {} and rebuilt the locked environment",
            python
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    ExitCode::SUCCESS
}

pub fn cmd_list(args: &[String]) -> ExitCode {
    if !args.is_empty() {
        eprintln!("usage: sema list");
        return ExitCode::from(2);
    }
    let (native, specs) = match current_manifest() {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("sema list: {error}");
            return ExitCode::FAILURE;
        }
    };
    let direct = specs.values().cloned().collect::<Vec<_>>();
    if !direct.is_empty() || Path::new(".sema/packages.lock").exists() {
        let result = require_uv()
            .and_then(|uv| validate_locked_tool(&uv))
            .and_then(|_| validate_hash_lock(Path::new(".sema/packages.lock"), &direct));
        if let Err(error) = result {
            eprintln!("sema list: {error}");
            return ExitCode::FAILURE;
        }
    }
    let mut declared = native;
    declared.extend(direct);
    declared.sort();
    println!("[sema] declared packages ({}):", declared.len());
    for p in &declared {
        println!("  - {p}");
    }
    if Path::new(".sema/packages.lock").exists() {
        println!("[sema] verified lock: .sema/packages.lock");
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sema-pkg-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn uv_admission_accepts_only_the_pinned_version_with_optional_build_tag() {
        assert!(is_pinned_uv_version(&format!("uv {UV_VERSION}")));
        assert!(is_pinned_uv_version(&format!(
            "uv {UV_VERSION} (2b5d65e61 2025-12-09)"
        )));
        for rejected in [
            format!("uv {UV_VERSION}1"),
            format!("uv {UV_VERSION}-dev"),
            format!("uv {UV_VERSION} extra"),
            format!("uv {UV_VERSION} (tag)\nuv 9.9.9"),
            "uv 0.0.1".to_string(),
        ] {
            assert!(!is_pinned_uv_version(&rejected), "{rejected}");
        }
    }

    #[test]
    fn interpreter_path_and_toml_strings_are_platform_safe() {
        let path = python_in_env(Path::new("venv"));
        if cfg!(windows) {
            assert_eq!(path, PathBuf::from("venv/Scripts/python.exe"));
        } else {
            assert_eq!(path, PathBuf::from("venv/bin/python3"));
        }
        assert_eq!(
            toml_basic_string("C:\\Users\\a\"b\npython.exe"),
            "\"C:\\\\Users\\\\a\\\"b\\npython.exe\""
        );
    }

    #[test]
    fn failed_multi_artifact_commit_restores_every_previous_path() {
        let root = root("rollback");
        let old_dir = root.join("venv");
        let old_manifest = root.join("packages.txt");
        let old_file = root.join("sema.toml");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join("marker"), "old-env").unwrap();
        std::fs::write(&old_manifest, "old-manifest").unwrap();
        std::fs::write(&old_file, "old-config").unwrap();
        let new_dir = root.join("new-venv");
        let new_manifest = root.join("new-packages.txt");
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::write(new_dir.join("marker"), "new-env").unwrap();
        std::fs::write(&new_manifest, "new-manifest").unwrap();
        let missing_config = root.join("missing-config-stage");
        let result = commit_package_state(
            &[new_dir, new_manifest, missing_config],
            &[old_dir.clone(), old_manifest.clone(), old_file.clone()],
        );
        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(old_dir.join("marker")).unwrap(),
            "old-env"
        );
        assert_eq!(
            std::fs::read_to_string(old_manifest).unwrap(),
            "old-manifest"
        );
        assert_eq!(std::fs::read_to_string(old_file).unwrap(), "old-config");
        let _ = std::fs::remove_dir_all(root);
    }
}
