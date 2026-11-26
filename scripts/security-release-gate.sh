#!/usr/bin/env bash
# Sema-local dependency, provenance, and reviewed-surface release gate.
set -euo pipefail

readonly CARGO_DENY_VERSION="0.19.4"
readonly OSV_VERSION="2.3.8"
readonly TOOL_ROOT="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/sema-security-tools"
readonly BIN_DIR="$TOOL_ROOT/bin"
readonly SURFACE_INVENTORY="security/source-surfaces.sha256"
readonly LICENSE_POLICY="security/license-policy.toml"
readonly ATTRIBUTION_INVENTORY="security/third-party-licenses.tsv"
# Python runs only from a venv. workflow_gate.py's security phase passes its
# locked framework-oracles interpreter; locally, create the default with
# `uv sync --locked --no-dev --project .github/framework-oracles`.
readonly PYTHON="${PYTHON:-.github/framework-oracles/.venv/bin/python}"

readonly -a EXPECTED_LOCKS=(
  .github/framework-oracles/uv.lock
  .github/quarks-oracle/uv.lock
  .github/science-oracles/uv.lock
  Cargo.lock
  crates/sema-node/Cargo.lock
  crates/sema-py/Cargo.lock
  crates/sema-py/uv.lock
  debug-ui/package-lock.json
  docs-site/package-lock.json
  editors/vscode/package-lock.json
  grammar/tree-sitter-sema/package-lock.json
  packaging/pypi/uv.lock
  pilot/showcase/uv.lock
  sdk/python/uv.lock
  tools/intelligence/package-lock.json
)

readonly -a CARGO_MANIFESTS=(
  Cargo.toml
  crates/sema-node/Cargo.toml
  crates/sema-py/Cargo.toml
)

die() {
  echo "security gate: $*" >&2
  exit 1
}

require_python() {
  [ -x "$PYTHON" ] \
    || die "no venv Python at $PYTHON; set PYTHON or run: uv sync --locked --no-dev --project .github/framework-oracles"
}

sha256_check() {
  local expected="$1"
  local file="$2"
  local actual
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file" | cut -d ' ' -f 1)"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file" | cut -d ' ' -f 1)"
  else
    die "sha256sum or shasum is required"
  fi
  [ "$actual" = "$expected" ] || die "SHA-256 mismatch for $file"
  echo "$file: OK"
}

sha256_value() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | cut -d ' ' -f 1
  else
    die "sha256sum or shasum is required"
  fi
}

verify_submodule_boundaries() {
  "$PYTHON" - <<'PY'
import configparser
import subprocess
from pathlib import Path
expected = {".harness", "examples/biological-computer", "examples/magna-ev-digital-twin", "flymatter"}
config = configparser.ConfigParser()
config.read(".gitmodules")
declared = {config[section]["path"] for section in config.sections()}
if declared != expected or len(config.sections()) != len(expected):
    raise SystemExit("security gate: declared submodule boundary drift")
records = subprocess.check_output(["git", "ls-files", "--stage", "-z", "--", *sorted(expected)]).decode().split("\0")
actual = {}
for record in filter(None, records):
    metadata, path = record.split("\t", 1)
    mode, revision, stage = metadata.split()
    if mode != "160000" or stage != "0" or path in actual:
        raise SystemExit("security gate: submodule boundary is not an unconflicted gitlink")
    actual[path] = revision
if set(actual) != expected:
    raise SystemExit("security gate: missing declared gitlink")
PY
}

discover_locks() {
  verify_submodule_boundaries
  find . \
    \( -path './.git' -o -path './.astro' -o -path './.sema' -o -path './node_modules' \
    -o -path './target' -o -path './vendor' -o -path '*/node_modules' -o -path '*/target' \
    -o -path './examples/biological-computer' -o -path './examples/magna-ev-digital-twin' \
    -o -path './flymatter' -o -path './.harness' \) -prune -o -type f \
    \( -name Cargo.lock -o -name package-lock.json -o -name uv.lock \) -print \
    | while IFS= read -r path; do printf '%s\n' "${path#./}"; done | LC_ALL=C sort
}

verify_lock_inventory() {
  local actual expected path
  # Upstream crate lockfiles are archival provenance, not Sema resolution roots.
  # Validate every vendored byte before excluding that exact source root.
  "$PYTHON" scripts/validate_rust_vendor.py || die "Rust vendor provenance changed"
  actual="$(mktemp)"
  expected="$(mktemp)"
  printf '%s\n' "${EXPECTED_LOCKS[@]}" | LC_ALL=C sort >"$expected"
  discover_locks >"$actual"
  if ! cmp -s "$expected" "$actual"; then
    diff -u "$expected" "$actual" >&2 || true
    rm -f "$actual" "$expected"
    die "lock inventory drifted; every supported resolution lock must be explicit"
  fi
  rm -f "$actual" "$expected"
}

discover_surface_files() {
  local file
  # This expression finds Rust unsafe/FFI/process loading, subprocess bridges,
  # remote browser scripts, and shell-piped downloads that require review.
  local pattern='unsafe[[:space:]]*(\{|fn|impl|trait)|extern[[:space:]]+"C"|libloading(::|[[:space:]])|Command::new|std::process::Command|subprocess\.|child_process|<script[^>]+https://|curl[^|]*\|[[:space:]]*(sh|bash)'
  {
    printf '%s\n' \
      Cargo.toml \
      crates/sema-cli/Cargo.toml \
      crates/sema-lsp/Cargo.toml \
      crates/sema-model/Cargo.toml \
      crates/sema-model/src/bundle.rs \
      crates/sema-model/src/lib.rs \
      crates/sema-runtime/src/capability.rs \
      crates/sema-runtime/src/circuit_store.rs \
      crates/sema-runtime/src/config.rs \
      crates/sema-runtime/src/interp.rs \
      crates/sema-runtime/src/prelude.rs \
      crates/sema-runtime/src/realmodel.rs \
      crates/sema-runtime/src/semantic.rs \
      packaging/models/manifest-v1.json \
      packaging/test_validate_installed_cli.py \
      packaging/validate_installed_cli.py \
      scripts/get-models.sh \
      scripts/install_models.py \
      scripts/install.ps1 \
      scripts/test_install.sh \
      scripts/test_install_models.py \
      scripts/test-real-model-e2e.sh \
      scripts/test-release-examples.sh \
      scripts/test_install_windows.ps1 \
      tools/intelligence/compiler.mjs \
      tools/intelligence/install.mjs \
      tools/intelligence/cli.mjs \
      tools/intelligence/transport.mjs \
      tools/intelligence/graph.mjs \
      tools/intelligence/guidance.mjs \
      docs-site/astro.config.mjs \
      docs-site/scripts/search-index.mjs \
      docs-site/scripts/validate-site.py \
      docs-site/src/components/Search.astro \
      docs-site/src/search/contract.mjs \
      docs-site/src/search/search.worker.ts \
      docs-site/src/styles/custom.css \
      docs-site/nginx.conf \
      security/rust-vendor.json \
      scripts/validate_rust_vendor.py \
      scripts/validate_workflow_structure.py \
      scripts/test_publish_release.py \
      security/license-release-surfaces.toml \
      scripts/run_local_sast.py \
      scripts/test_run_local_sast.py \
      scripts/test_local_sast_engines.py \
      security/sast/tools.lock.json \
      security/sast/local-rules.json \
      security/sast/dispositions.json \
      security/sast/evidence.schema.json \
      security/sast/licenses/local-rules-LICENSE \
      security/sast/licenses/opengrep-LICENSE \
      security/sast/licenses/semgrep-LICENSE \
      security/sast/licenses/zizmor-LICENSE \
      security/sast/licenses/trailofbits-LICENSE
    find crates -type f \( -path '*/src/*.rs' -o -name build.rs \) -print
    find scripts .github/workflows editors/vscode/src grammar/tree-sitter-sema/scripts \
      packaging/pypi tools/intelligence docs-site/scripts \
      -type d -name node_modules -prune -o \
      -type f \( -name '*.yml' -o -name '*.yaml' -o -name '*.ts' -o -name '*.js' \
      -o -name '*.mjs' -o -name '*.cjs' -o -name '*.py' -o -name '*.sh' \) -print
  } | LC_ALL=C sort -u | while IFS= read -r file; do
    if [ "${file##*/}" = "build.rs" ] \
      || [[ "${file##*/}" = install*.sh ]] \
      || [[ "$file" = .github/workflows/* ]] \
      || [[ "$file" = packaging/pypi/sync_runtime_assets.py ]] \
      || [[ "$file" = packaging/pypi/validate_packages.py ]] \
      || [[ "$file" = packaging/pypi/validate_packages.sh ]] \
      || [[ "$file" = packaging/models/manifest-v1.json ]] \
      || [[ "$file" = packaging/test_validate_installed_cli.py ]] \
      || [[ "$file" = packaging/validate_installed_cli.py ]] \
      || [[ "$file" = scripts/get-models.sh ]] \
      || [[ "$file" = scripts/install_models.py ]] \
      || [[ "$file" = scripts/install.ps1 ]] \
      || [[ "$file" = scripts/test_install.sh ]] \
      || [[ "$file" = scripts/test_install_models.py ]] \
      || [[ "$file" = scripts/test-real-model-e2e.sh ]] \
      || [[ "$file" = scripts/test-release-examples.sh ]] \
      || [[ "$file" = scripts/test_install_windows.ps1 ]] \
      || [[ "$file" = Cargo.toml ]] \
      || [[ "$file" = crates/sema-cli/Cargo.toml ]] \
      || [[ "$file" = crates/sema-lsp/Cargo.toml ]] \
      || [[ "$file" = crates/sema-model/Cargo.toml ]] \
      || [[ "$file" = crates/sema-model/src/bundle.rs ]] \
      || [[ "$file" = crates/sema-model/src/lib.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/capability.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/circuit_store.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/config.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/interp.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/prelude.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/realmodel.rs ]] \
      || [[ "$file" = crates/sema-runtime/src/semantic.rs ]] \
      || [[ "$file" = security/license-release-surfaces.toml ]] \
      || [[ "$file" = security/sast/* ]] \
      || [[ "$file" = scripts/*local_sast*.py ]] \
      || [[ "$file" = security/rust-vendor.json ]] \
      || [[ "$file" = scripts/validate_rust_vendor.py ]] \
      || [[ "$file" = scripts/release_sbom.py ]] \
      || [[ "$file" = tools/intelligence/compiler.mjs ]] \
      || [[ "$file" = tools/intelligence/install.mjs ]] \
      || [[ "$file" = tools/intelligence/cli.mjs ]] \
      || [[ "$file" = tools/intelligence/transport.mjs ]] \
      || [[ "$file" = tools/intelligence/graph.mjs ]] \
      || [[ "$file" = tools/intelligence/guidance.mjs ]] \
      || [[ "$file" = scripts/collect_python_license_evidence.py ]] \
      || [[ "$file" = scripts/validate_non_rust_licenses.py ]] \
      || [[ "$file" = scripts/validate_workflow_structure.py ]] \
      || [[ "$file" = scripts/test_publish_release.py ]] \
      || [[ "$file" = docs-site/astro.config.mjs ]] \
      || [[ "$file" = docs-site/scripts/search-index.mjs ]] \
      || [[ "$file" = docs-site/scripts/validate-site.py ]] \
      || [[ "$file" = docs-site/src/components/Search.astro ]] \
      || [[ "$file" = docs-site/src/search/contract.mjs ]] \
      || [[ "$file" = docs-site/src/search/search.worker.ts ]] \
      || [[ "$file" = docs-site/src/styles/custom.css ]] \
      || [[ "$file" = docs-site/nginx.conf ]] \
      || grep -IEq "$pattern" "$file"; then
      printf '%s\n' "$file"
    fi
  done | LC_ALL=C sort -u
}

verify_workflow_structure() {
  "$PYTHON" scripts/validate_workflow_structure.py || die "workflow security boundary drift"
}

verify_surface_inventory() {
  local actual expected expected_hash file line recorded_hash
  actual="$(mktemp)"
  expected="$(mktemp)"
  discover_surface_files >"$actual"
  : >"$expected"
  while IFS= read -r line; do
    case "$line" in
      ''|'#'*) continue ;;
    esac
    recorded_hash="${line%%  *}"
    file="${line#*  }"
    [ "$recorded_hash" != "$line" ] || die "malformed source inventory entry: $line"
    [ -f "$file" ] || die "reviewed source surface disappeared: $file"
    expected_hash="$(sha256_value "$file")"
    [ "$expected_hash" = "$recorded_hash" ] || die "reviewed source surface changed: $file"
    printf '%s\n' "$file" >>"$expected"
  done <"$SURFACE_INVENTORY"
  LC_ALL=C sort -u -o "$expected" "$expected"
  if ! cmp -s "$expected" "$actual"; then
    diff -u "$expected" "$actual" >&2 || true
    rm -f "$actual" "$expected"
    die "sensitive source-surface set drifted; review it before refreshing hashes"
  fi
  rm -f "$actual" "$expected"
}

download_verified() {
  local url="$1"
  local expected="$2"
  local output="$3"
  curl --proto '=https' --tlsv1.2 --fail --location --silent --show-error \
    --retry 3 --output "$output" "$url"
  sha256_check "$expected" "$output"
}

install_security_tools() {
  local cargo_asset cargo_hash osv_asset osv_hash platform machine archive extracted candidate
  platform="$(uname -s)"
  machine="$(uname -m)"
  case "$platform/$machine" in
    Linux/x86_64)
      cargo_asset="cargo-deny-$CARGO_DENY_VERSION-x86_64-unknown-linux-musl.tar.gz"
      cargo_hash="3bd58b784e83715b86ddbc9deac591890372ec77fda5741bb0826970b958506f"
      osv_asset="osv-scanner_linux_amd64"
      osv_hash="bc98e15319ed0d515e3f9235287ba53cdc5535d576d24fd573978ecfe9ab92dc"
      ;;
    Linux/aarch64|Linux/arm64)
      cargo_asset="cargo-deny-$CARGO_DENY_VERSION-aarch64-unknown-linux-musl.tar.gz"
      cargo_hash="c32ded194b38b48e0b44a838a0d85c856120801e1253fc7febf6f2e48ccb84d8"
      osv_asset="osv-scanner_linux_arm64"
      osv_hash="8158b18edd2d03b1a30d905ca91b032bc62262167be8f206c27114f08823e27c"
      ;;
    Darwin/x86_64)
      cargo_asset="cargo-deny-$CARGO_DENY_VERSION-x86_64-apple-darwin.tar.gz"
      cargo_hash="90fb22528daae11d0ce68cd968ea1f8e4d852b33510d0243d8c6666fc1dbea16"
      osv_asset="osv-scanner_darwin_amd64"
      osv_hash="b8a80a9f14ca4c0cd0fc2d351b28f740da9e6a5b18385ac9f9d083360b5b504e"
      ;;
    Darwin/arm64|Darwin/aarch64)
      cargo_asset="cargo-deny-$CARGO_DENY_VERSION-aarch64-apple-darwin.tar.gz"
      cargo_hash="2437a51d904b29abe2d3aa9ea87e353c86cff108d519ba1e5fb495bb28e7fbaf"
      osv_asset="osv-scanner_darwin_arm64"
      osv_hash="a8cd6507b06239f463a7642430cfd2d154882f150f6e30cdc0653e28dfc34216"
      ;;
    *) die "unsupported security-tool platform: $platform/$machine" ;;
  esac

  rm -rf "$TOOL_ROOT"
  mkdir -p "$BIN_DIR"
  archive="$TOOL_ROOT/$cargo_asset"
  extracted="$TOOL_ROOT/cargo-deny"
  mkdir -p "$extracted"
  download_verified \
    "https://github.com/EmbarkStudios/cargo-deny/releases/download/$CARGO_DENY_VERSION/$cargo_asset" \
    "$cargo_hash" "$archive"
  tar -xzf "$archive" -C "$extracted"
  candidate="$(find "$extracted" -type f -name cargo-deny -print)"
  [ -n "$candidate" ] && [ "${candidate#*$'\n'}" = "$candidate" ] \
    || die "cargo-deny archive did not contain exactly one binary"
  cp "$candidate" "$BIN_DIR/cargo-deny"
  chmod 0755 "$BIN_DIR/cargo-deny"

  download_verified \
    "https://github.com/google/osv-scanner/releases/download/v$OSV_VERSION/$osv_asset" \
    "$osv_hash" "$BIN_DIR/osv-scanner"
  chmod 0755 "$BIN_DIR/osv-scanner"

  "$BIN_DIR/cargo-deny" --version | grep -Fx "cargo-deny $CARGO_DENY_VERSION"
  # This expression requires 2.3.8 as a complete numeric version token.
  "$BIN_DIR/osv-scanner" --version \
    | grep -Eq '(^|[^0-9])2\.3\.8([^0-9]|$)' \
    || die "unexpected OSV Scanner version"
}

verify_cargo_locks_and_attribution() {
  local actual manifest metadata status=0
  actual="$(mktemp)"
  : >"$actual"
  for manifest in "${CARGO_MANIFESTS[@]}"; do
    echo "security gate: validating locked graph for $manifest"
    metadata="$(mktemp)"
    if cargo metadata --locked --all-features --format-version 1 \
      --manifest-path "$manifest" >"$metadata"; then
      "$PYTHON" scripts/validate_rust_vendor.py --metadata "$metadata" \
        >>"$actual" || status=1
    else
      status=1
    fi
    rm -f "$metadata"
  done
  [ "$status" -eq 0 ] || {
    rm -f "$actual"
    return "$status"
  }
  LC_ALL=C sort -u -o "$actual" "$actual"
  if ! cmp -s "$ATTRIBUTION_INVENTORY" "$actual"; then
    diff -u "$ATTRIBUTION_INVENTORY" "$actual" >&2 || true
    rm -f "$actual"
    echo "security gate: third-party attribution inventory drifted" >&2
    return 1
  fi
  rm -f "$actual"
  grep -Fxq 'status = "technical-policy"' "$LICENSE_POLICY" || {
    echo "security gate: third-party license technical policy is not approved" >&2
    status=1
  }
  return "$status"
}

verify_non_rust_attribution() {
  local surface="${1:-}"
  require_python
  if [ -n "$surface" ]; then
    "$PYTHON" scripts/validate_non_rust_licenses.py --surface "$surface"
  else
    "$PYTHON" scripts/validate_non_rust_licenses.py
  fi
}

run_cargo_deny() {
  local manifest metadata status=0
  for manifest in "${CARGO_MANIFESTS[@]}"; do
    metadata="$(mktemp)"
    cargo metadata --locked --all-features --format-version 1 \
      --manifest-path "$manifest" >"$metadata"
    echo "security gate: cargo-deny dependency policy for $manifest"
    "$BIN_DIR/cargo-deny" --locked --all-features --manifest-path "$manifest" \
      check --metadata-path "$metadata" advisories bans sources || status=1
    echo "security gate: cargo-deny permissive-license policy for $manifest"
    "$BIN_DIR/cargo-deny" --locked --all-features --manifest-path "$manifest" \
      check --metadata-path "$metadata" licenses || status=1
    rm -f "$metadata"
  done
  return "$status"
}

run_osv() {
  local lock status=0
  export OSV_SCANNER_LOCAL_DB_CACHE_DIRECTORY="$TOOL_ROOT/osv-db"
  for lock in "${EXPECTED_LOCKS[@]}"; do
    echo "security gate: OSV offline known-advisory scan for $lock"
    # Offline vulnerability matching keeps dependency metadata local. Each
    # lock requests its ecosystem's public database before local matching;
    # already-cached ecosystems are reused.
    "$BIN_DIR/osv-scanner" scan source --lockfile="$lock" \
      --config=osv-scanner.toml --offline \
      --offline-vulnerabilities --download-offline-databases || status=1
  done
  return "$status"
}

main() {
  local mode="" surface="" status=0 files file hash
  if [ "$#" -eq 1 ]; then
    case "$1" in
      --list-locks) require_python; discover_locks; return ;;
      --list-surfaces) discover_surface_files; return ;;
      --surface-template)
        files="$(discover_surface_files)" || die "source discovery failed"
        while IFS= read -r file; do
          hash="$(sha256_value "$file")" || die "cannot hash source surface $file"
          printf '%s  %s\n' "$hash" "$file"
        done <<<"$files"
        return
        ;;
    esac
  fi
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --structure-only)
        [ -z "$mode" ] || die "--structure-only may be supplied only once"
        mode="--structure-only"
        shift
        ;;
      --surface)
        [ -z "$surface" ] && [ "$#" -ge 2 ] || die "--surface requires one unique value"
        surface="$2"
        shift 2
        ;;
      *) die "usage: $0 [--structure-only] [--surface NAME] | --list-locks | --list-surfaces | --surface-template" ;;
    esac
  done
  require_python
  verify_lock_inventory
  verify_workflow_structure
  verify_surface_inventory
  verify_cargo_locks_and_attribution || status=1
  verify_non_rust_attribution "$surface" || status=1
  if [ "$mode" = "--structure-only" ]; then
    return "$status"
  fi

  install_security_tools
  run_cargo_deny || status=1
  run_osv || status=1
  [ "$status" -eq 0 ] \
    || die "one or more checks failed; passing means no known findings in covered inputs, not zero vulnerabilities"
}

main "$@"
