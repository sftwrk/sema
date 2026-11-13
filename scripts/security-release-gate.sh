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

readonly -a EXPECTED_LOCKS=(
  .github/science-oracles/uv.lock
  Cargo.lock
  crates/sema-node/Cargo.lock
  crates/sema-py/Cargo.lock
  crates/sema-py/uv.lock
  debug-ui/package-lock.json
  docs-site/package-lock.json
  editors/vscode/package-lock.json
  examples/biological-computer/uv.lock
  examples/biological-computer/viewer/package-lock.json
  grammar/tree-sitter-sema/package-lock.json
  packaging/pypi/uv.lock
  pilot/showcase/uv.lock
  sdk/python/uv.lock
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

verify_lock_inventory() {
  local actual expected path
  actual="$(mktemp)"
  expected="$(mktemp)"
  printf '%s\n' "${EXPECTED_LOCKS[@]}" | LC_ALL=C sort >"$expected"
  while IFS= read -r path; do
    printf '%s\n' "${path#./}"
  done < <(
    find . \
      \( -path './.git' -o -path './.astro' -o -path './.sema' -o -path './node_modules' \
      -o -path './target' -o -path '*/node_modules' -o -path '*/target' \) \
      -prune -o -type f \
      \( -name Cargo.lock -o -name package-lock.json -o -name uv.lock \) -print
  ) | LC_ALL=C sort >"$actual"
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
      security/license-release-surfaces.toml
    find crates -type f \( -path '*/src/*.rs' -o -name build.rs \) -print
    find scripts .github/workflows editors/vscode/src grammar/tree-sitter-sema/scripts \
      packaging/pypi \
      -type f \( -name '*.yml' -o -name '*.yaml' -o -name '*.ts' -o -name '*.js' \
      -o -name '*.py' -o -name '*.sh' \) -print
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
      || [[ "$file" = scripts/release_sbom.py ]] \
      || [[ "$file" = scripts/validate_non_rust_licenses.py ]] \
      || grep -IEq "$pattern" "$file"; then
      printf '%s\n' "$file"
    fi
  done | LC_ALL=C sort -u
}

verify_workflow_structure() {
  local dist_manifest_count file ref_name_count verify_release_count write_count
  local -a workflow_files
  # This expression rejects download-to-shell and PowerShell download-to-iex
  # execution in every owned workflow or release/security script.
  local remote_exec='curl[^|]*\|[[:space:]]*(sh|bash)|irm[^|]*\|[[:space:]]*iex'
  if grep -ERn "$remote_exec" .github/workflows scripts; then
    die "remote pipe-to-shell execution is forbidden"
  fi
  grep -RFn '${{ matrix.install_dist.run }}' .github/workflows >/dev/null \
    && die "dynamic cargo-dist bootstrap returned"
  workflow_files=()
  for file in .github/workflows/*.yml .github/workflows/*.yaml; do
    [ -f "$file" ] || continue
    workflow_files[${#workflow_files[@]}]="$file"
  done
  [ "${#workflow_files[@]}" -gt 0 ] || die "no GitHub workflow files found"
  # The first expression selects every `uses:` entry. Local `./...` workflows
  # are allowed; the second expression requires every remote action to have a
  # normal owner/repository[/path] identity and immutable lowercase commit SHA.
  awk '
    /^[[:space:]]*(-[[:space:]]+)?uses:[[:space:]]+/ {
      value = $0
      sub(/^[[:space:]]*(-[[:space:]]+)?uses:[[:space:]]+/, "", value)
      sub(/[[:space:]]+#.*$/, "", value)
      sub(/^"/, "", value)
      sub(/"$/, "", value)
      if (value ~ /^\.\//) next
      valid = value ~ /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(\/[A-Za-z0-9_.\/-]+)?@[0-9a-f]+$/
      sha = value
      sub(/^.*@/, "", sha)
      if (!valid || length(sha) != 40) {
        print FILENAME ":" FNR ": remote action is not pinned to a 40-digit commit" > "/dev/stderr"
        invalid = 1
      }
    }
    END { exit invalid }
  ' "${workflow_files[@]}" \
    || die "every remote GitHub Action must use an immutable commit"
  grep -Fxq '  contents: read' .github/workflows/release.yml \
    || die "release workflow must default to contents: read"
  write_count="$(grep -Fc 'contents: write' .github/workflows/release.yml)"
  [ "$write_count" -eq 1 ] || die "release workflow must have exactly one contents: write grant"
  for permission in 'id-token: write' 'attestations: write' 'artifact-metadata: write'; do
    permission_count="$(grep -Fc "$permission" .github/workflows/release.yml)"
    [ "$permission_count" -eq 1 ] \
      || die "release workflow must grant $permission exactly once"
  done
  attest_count="$(grep -Fc \
    'uses: actions/attest@c32b4b8b198b65d0bd9d63490e847ff7b53989d4' \
    .github/workflows/release.yml)"
  [ "$attest_count" -eq 2 ] \
    || die "release workflow must create exactly one provenance and one SBOM attestation"
  subject_count="$(grep -Fc \
    'subject-checksums: artifacts/sema-release-subjects.sha256' \
    .github/workflows/release.yml)"
  [ "$subject_count" -eq 2 ] \
    || die "both release attestations must bind the immutable subject inventory"
  grep -Fq 'sbom-path: artifacts/sema-release.spdx.json' .github/workflows/release.yml \
    || die "release SBOM attestation must bind the published SPDX document"
  for evidence in \
    sema-build-provenance.sigstore.json \
    sema-release-sbom.sigstore.json \
    sema-release.spdx.json \
    sema-release-subjects.sha256; do
    grep -Fq "artifacts/$evidence" .github/workflows/release.yml \
      || die "release evidence must be published: $evidence"
    grep -Fxq "  \"$evidence\"," security/license-release-surfaces.toml \
      || die "release evidence must be part of the exact hosted surface: $evidence"
  done
  if grep -Eq 'dist host .*--steps=(upload|release)' .github/workflows/release.yml; then
    die "cargo-dist must not publish before final hosted-surface validation"
  fi
  release_create_count="$(grep -Fc 'gh release create --verify-tag' .github/workflows/release.yml)"
  [ "$release_create_count" -eq 1 ] \
    || die "release workflow must have exactly one verified publication command"
  # These expressions recognize top-level job keys and require the sole write
  # permission to occur within the host publishing job.
  awk '
    /^  host:$/ { in_host = 1; next }
    /^  [A-Za-z0-9_-]+:$/ { in_host = 0 }
    in_host && /contents: write/ { found = 1 }
    END { exit(found ? 0 : 1) }
  ' .github/workflows/release.yml \
    || die "contents: write is not scoped to the host publishing job"
  # Require an executable preview guard inside each publishing shell block
  # before its first remote side effect. Merely counting matching text would
  # allow a moved or commented guard to satisfy the review gate.
  awk '
    BEGIN {
      expected_guard = "if [[ ! \"$DIST_TAG\" =~ ^v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)-preview\\.(0|[1-9][0-9]*)$ ]]; then"
    }
    /^      - id: plan$/ {
      step = "plan"
      guard_open = guard_rejects = guard_complete = 0
      next
    }
    /^        id: host$/ {
      step = "host"
      guard_open = guard_rejects = guard_complete = 0
      next
    }
    /^      - / {
      step = ""
      guard_open = guard_rejects = guard_complete = 0
    }
    step != "" {
      statement = $0
      sub(/^[[:space:]]+/, "", statement)
      if (statement == expected_guard) {
        guard_open = 1
        guard_rejects = guard_complete = 0
      } else if (guard_open && statement == "exit 1") {
        guard_rejects = 1
      } else if (guard_open && guard_rejects && statement == "fi") {
        guard_complete = 1
        guard_open = 0
      }
    }
    step == "plan" && /dist host/ && /--steps=create/ {
      if (!guard_complete) exit 1
      create_guarded = 1
    }
    step == "host" && /gh release create --verify-tag/ {
      if (!guard_complete) exit 1
      publish_guarded = 1
    }
    END { exit(create_guarded && publish_guarded ? 0 : 1) }
  ' .github/workflows/release.yml \
    || die "unsigned release publication must be guarded before cargo-dist planning and GitHub publication"
  grep -Fq 'unsigned publication is restricted to vX.Y.Z-preview.N tags' \
    .github/workflows/release.yml \
    || die "unsigned release publication must fail closed with a clear diagnostic"
  grep -Fxq '  scientific-machine-evidence:' .github/workflows/release.yml \
    || die "release workflow must define the scientific machine-evidence job"
  grep -Fq "needs.scientific-machine-evidence.result == 'success'" \
    .github/workflows/release.yml \
    || die "release publishing must fail closed on scientific machine evidence"
  grep -Fq 'name: artifacts-scientific-machine-evidence' \
    .github/workflows/release.yml \
    || die "canonical scientific evidence must enter the hosted artifact set"
  grep -Fq 'scientific_machine_evidence.py verify-release' \
    .github/workflows/release.yml \
    || die "host must revalidate packaged archives before publication"
  verify_release_count="$(grep -Fc 'scientific_machine_evidence.py verify-release' \
    .github/workflows/release.yml)"
  [ "$verify_release_count" -eq 2 ] \
    || die "host must verify both staged and final GitHub-release artifact directories"
  grep -Fq -- '--evidence artifacts/domain_ops.construct_modular-machine-evidence-v2.json' \
    .github/workflows/release.yml \
    || die "GitHub Release upload directory must be revalidated immediately before publication"
  grep -Fq 'domain_ops.construct_modular-machine-evidence-v2.*.report.json' \
    .github/workflows/release.yml \
    || die "archive-bound scientific raw reports must be retained with final evidence"
  grep -Fq 'bash scripts/security-release-gate.sh --surface github-cargo-dist' \
    .github/workflows/release-gate.yml \
    || die "cargo-dist publication must use the exact reviewed non-Rust release surface"
  dist_manifest_count="$(grep -Fc -- '--dist-manifest' .github/workflows/release.yml)"
  [ "$dist_manifest_count" -eq 2 ] \
    || die "both staged and hosted paths must validate an exact generated artifact manifest"
  grep -Fq -- '--artifacts-dir artifacts' .github/workflows/release.yml \
    || die "GitHub Release upload directory must match the exact artifact allowlist"
  grep -Fq -- '--artifacts-dir target/distrib' .github/workflows/release.yml \
    || die "cargo-dist prehost directory must match the exact artifact allowlist"
  grep -Fq -- '--artifact-phase prehost' .github/workflows/release.yml \
    || die "release assembly must validate the complete prehost artifact phase"
  grep -Fq -- '--prepare-host' .github/workflows/release.yml \
    || die "cargo-dist build manifests must be validated and normalized before hosting"
  grep -Fq -- '--artifact-phase hosted' .github/workflows/release.yml \
    || die "GitHub Release creation must validate the complete hosted artifact phase"
  grep -Fq 'sema-installers.sha256' .github/workflows/release.yml \
    || die "generated installer bytes must be checksum-bound across publication"
  grep -Fq -- '--output-format=json --no-local-paths' .github/workflows/release.yml \
    || die "published cargo-dist metadata must not retain runner-local paths"
  ref_name_count="$(grep -Fc 'github.ref_name' .github/workflows/release.yml)"
  [ "$ref_name_count" -eq 2 ] \
    || die "release tags may appear only in inert outputs and environment values"
  grep -Fq -- '--notes-file "$RUNNER_TEMP/notes.txt" -- "$RELEASE_TAG"' \
    .github/workflows/release.yml \
    || die "GitHub release creation must delimit the environment-provided tag"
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
      jq -r --arg manifest "$manifest" \
        '.packages[] | select(.source != null) | [.name, .version, (.license // "<missing>")] | @tsv' \
        "$metadata" >>"$actual"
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
  command -v python3 >/dev/null 2>&1 || die "Python 3.11+ is required for license validation"
  if [ -n "$surface" ]; then
    python3 scripts/validate_non_rust_licenses.py --surface "$surface"
  else
    python3 scripts/validate_non_rust_licenses.py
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
  local mode="" surface="" status=0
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
      *) die "usage: $0 [--structure-only] [--surface NAME]" ;;
    esac
  done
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
