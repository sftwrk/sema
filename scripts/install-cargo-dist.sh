#!/usr/bin/env bash
# Install the exact cargo-dist binary used by Sema release CI.
set -euo pipefail

readonly VERSION="0.32.0"
readonly RELEASE="https://github.com/axodotdev/cargo-dist/releases/download/v$VERSION"
readonly BIN_DIR="${SEMA_DIST_BIN_DIR:-}"

die() {
  echo "cargo-dist bootstrap: $*" >&2
  exit 1
}

sha256_check() {
  local expected="$1"
  local file="$2"
  local actual
  # Hash standard input: GNU sha256sum escapes a file name holding a backslash (Windows
  # runner paths such as D:\a\_temp) and prefixes its output line with "\".
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum --binary < "$file" | cut -d " " -f 1)"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum --algorithm 256 --binary < "$file" | cut -d " " -f 1)"
  else
    die "sha256sum or shasum is required"
  fi
  [ "$actual" = "$expected" ] || die "SHA-256 mismatch for $file"
  echo "$file: OK"
}

platform_asset() {
  local platform="${1:-$(uname -s)/$(uname -m)}"
  case "$platform" in
    Linux/x86_64)
      echo "cargo-dist-x86_64-unknown-linux-musl.tar.xz 0d9dc001b0e937e9cc18e0dc11784aa7a3fd566656b07828d5e1d10ce1c1c48c tar"
      ;;
    Linux/aarch64|Linux/arm64)
      echo "cargo-dist-aarch64-unknown-linux-musl.tar.xz 16d4394af9b91366ca92cb4601a72dd0a209a49301ef535749e2141039e26ed6 tar"
      ;;
    Darwin/x86_64)
      echo "cargo-dist-x86_64-apple-darwin.tar.xz 6243464a8389e006b9256ee548bc795638f1a17113c1b6669c0e05ce89fd05c5 tar"
      ;;
    Darwin/arm64|Darwin/aarch64)
      echo "cargo-dist-aarch64-apple-darwin.tar.xz aa343b2ff78ec2981f17a65140250c5ad6062c74072163f68c5c2686d94763a7 tar"
      ;;
    MINGW*/*|MSYS*/*|CYGWIN*/*)
      echo "cargo-dist-x86_64-pc-windows-msvc.zip 26e845cabff12a92911ce960af73a86c8f9b2b2d9072b01dfe5b662acf044fa3 zip"
      ;;
    *) die "unsupported runner platform $platform" ;;
  esac
}

main() {
  local asset expected format archive extracted candidate destination root version
  [ -n "$BIN_DIR" ] || die "SEMA_DIST_BIN_DIR must name a caller-owned tool directory"
  root="$(mktemp -d "${SEMA_DIST_TEMP_ROOT:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}}/cargo-dist-$VERSION.XXXXXX")"
  read -r asset expected format < <(platform_asset)
  archive="$root/$asset"
  extracted="$root/extracted"
  mkdir -p "$extracted" "$BIN_DIR"
  curl --proto '=https' --tlsv1.2 --fail --location --silent --show-error \
    --retry 3 --output "$archive" "$RELEASE/$asset"
  sha256_check "$expected" "$archive"
  if [ "$format" = "zip" ]; then
    command -v powershell.exe >/dev/null 2>&1 \
      || die "PowerShell Expand-Archive is required on Windows"
    SEMA_DIST_ARCHIVE="$archive" SEMA_DIST_EXTRACTED="$extracted" \
      powershell.exe -NoProfile -NonInteractive -Command \
      'Expand-Archive -LiteralPath $env:SEMA_DIST_ARCHIVE -DestinationPath $env:SEMA_DIST_EXTRACTED -Force'
  else
    tar -xf "$archive" -C "$extracted"
  fi
  candidate="$(find "$extracted" -type f \( -name dist -o -name dist.exe \) -print)"
  if [ -z "$candidate" ]; then
    candidate="$(find "$extracted" -type f \( -name cargo-dist -o -name cargo-dist.exe \) -print)"
  fi
  [ -n "$candidate" ] && [ "${candidate#*$'\n'}" = "$candidate" ] \
    || die "verified archive did not contain exactly one dist binary"
  case "$candidate" in
    *.exe) destination="$BIN_DIR/dist.exe" ;;
    *) destination="$BIN_DIR/dist" ;;
  esac
  cp "$candidate" "$destination"
  chmod 0755 "$destination"
  version="$("$destination" --version)"
  version="${version%$'\r'}"
  [ "$version" = "dist $VERSION" ] || [ "$version" = "cargo-dist $VERSION" ] \
    || die "unexpected version: $version"
  if [ -n "${GITHUB_PATH:-}" ]; then
    echo "$BIN_DIR" >>"$GITHUB_PATH"
  fi
  printf '%s\n' "$destination"
  echo "cargo-dist bootstrap: verified $version ($asset)"
}

case "${1:-}" in
  '') main ;;
  --resolve-platform)
    [ "$#" -eq 2 ] || die "usage: $0 --resolve-platform OS/ARCH"
    platform_asset "$2"
    ;;
  --check-sha256)
    [ "$#" -eq 3 ] || die "usage: $0 --check-sha256 EXPECTED FILE"
    sha256_check "$2" "$3"
    ;;
  *) die "usage: $0 [--resolve-platform OS/ARCH | --check-sha256 EXPECTED FILE]" ;;
esac
