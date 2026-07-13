#!/usr/bin/env bash
# Install Sema on macOS / Linux: build the runtime, place the `sema` binary on
# PATH. Works anywhere Rust is available; signed prebuilt installers are
# produced separately through cargo-dist (see docs/INSTALL.md).
#
# Usage: scripts/install.sh [--features LIST] [--offline] [--prefix DIR]
#        scripts/install.sh --rollback [--prefix DIR]
# The legacy --with-models flag fails closed until model artifacts are pinned.
set -euo pipefail
cd "$(dirname "$0")/.."

PREFIX="${PREFIX:-$HOME/.local/bin}"
FEATURES=""
WITH_MODELS=0
ROLLBACK=0
OFFLINE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --with-models) WITH_MODELS=1; shift ;;
    --features)
      [ $# -ge 2 ] || { echo "--features requires a value" >&2; exit 2; }
      FEATURES="$2"
      shift 2
      ;;
    --prefix)
      [ $# -ge 2 ] || { echo "--prefix requires a value" >&2; exit 2; }
      PREFIX="$2"
      shift 2
      ;;
    --rollback) ROLLBACK=1; shift ;;
    --offline) OFFLINE=1; shift ;;
    *) echo "unknown option: $1"; exit 2 ;;
  esac
done

[ -n "$PREFIX" ] || { echo "--prefix must not be empty" >&2; exit 2; }
if [ "$ROLLBACK" = 1 ] && {
  [ "$WITH_MODELS" != 0 ] || [ -n "$FEATURES" ] || [ "$OFFLINE" != 0 ]
}; then
  echo "--rollback cannot be combined with build/model options" >&2
  exit 2
fi
if [ "$WITH_MODELS" = 1 ]; then
  echo "--with-models is unavailable until the model bundle has immutable URLs and SHA-256 pins" >&2
  exit 2
fi

DEST="$PREFIX/sema"
PREVIOUS="$PREFIX/sema.previous"
RECOVERY="$PREFIX/.sema-install.recovery"

reject_unsafe_path() {
  local path="$1"
  local label="$2"
  if [ -L "$path" ]; then
    echo "$label must not be a symlink: $path" >&2
    exit 1
  fi
  if [ -e "$path" ] && [ ! -f "$path" ]; then
    echo "$label must be a regular file: $path" >&2
    exit 1
  fi
}

if [ -L "$PREFIX" ]; then
  echo "install prefix must not be a symlink: $PREFIX" >&2
  exit 1
fi
if [ -e "$PREFIX" ] && [ ! -d "$PREFIX" ]; then
  echo "install prefix must be a directory: $PREFIX" >&2
  exit 1
fi
mkdir -p "$PREFIX"
if [ -L "$PREFIX" ] || [ ! -d "$PREFIX" ]; then
  echo "install prefix must resolve to a real directory: $PREFIX" >&2
  exit 1
fi
reject_unsafe_path "$DEST" "installed Sema binary"
reject_unsafe_path "$PREVIOUS" "previous Sema binary"
reject_unsafe_path "$RECOVERY" "installer recovery binary"

recover_interrupted_replacement() {
  [ -f "$RECOVERY" ] || return 0
  "$RECOVERY" --version >/dev/null || {
    echo "installer recovery binary failed verification" >&2
    exit 1
  }
  if [ ! -e "$DEST" ]; then
    mv -f "$RECOVERY" "$DEST"
    return 0
  fi
  if ! "$DEST" --version >/dev/null; then
    mv -f "$RECOVERY" "$DEST"
    return 0
  fi
  if cmp -s "$RECOVERY" "$DEST"; then
    rm -f "$RECOVERY"
  else
    mv -f "$RECOVERY" "$PREVIOUS"
  fi
}

stage_recovery() {
  local source="$1"
  local staged
  staged="$(mktemp "$PREFIX/.sema-recovery-stage.XXXXXX")"
  if ! install -m 0755 "$source" "$staged"; then
    rm -f "$staged"
    return 1
  fi
  if ! "$staged" --version >/dev/null; then
    rm -f "$staged"
    echo "installed Sema binary failed recovery verification" >&2
    return 1
  fi
  if ! mv -f "$staged" "$RECOVERY"; then
    rm -f "$staged"
    return 1
  fi
}

recover_interrupted_replacement

if [ "$ROLLBACK" = 1 ]; then
  [ -f "$PREVIOUS" ] || { echo "no previous Sema binary at $PREVIOUS" >&2; exit 1; }
  CANDIDATE="$(mktemp "$PREFIX/.sema-rollback-candidate.XXXXXX")"
  trap 'rm -f "$CANDIDATE"' EXIT
  HAD_CURRENT=0
  if [ -f "$DEST" ]; then
    stage_recovery "$DEST"
    HAD_CURRENT=1
  fi
  install -m 0755 "$PREVIOUS" "$CANDIDATE"
  if ! "$CANDIDATE" --version >/dev/null; then
    echo "rollback candidate failed verification" >&2
    exit 1
  fi
  mv -f "$CANDIDATE" "$DEST"
  if ! "$DEST" --version >/dev/null; then
    if [ "$HAD_CURRENT" = 1 ]; then
      mv -f "$RECOVERY" "$DEST"
    else
      rm -f "$DEST"
    fi
    echo "rollback candidate failed final-path verification" >&2
    exit 1
  fi
  if [ "$HAD_CURRENT" = 1 ]; then
    if ! mv -f "$RECOVERY" "$PREVIOUS"; then
      echo "could not retain the replaced Sema binary; recovery is preserved at $RECOVERY" >&2
      exit 1
    fi
  else
    rm -f "$PREVIOUS"
  fi
  trap - EXIT
  echo "rolled back: $DEST"
  "$DEST" --version
  exit 0
fi

command -v cargo >/dev/null || { echo "Rust/cargo required: https://rustup.rs"; exit 1; }
command -v file >/dev/null || {
  echo "the 'file' utility is required to verify the built architecture" >&2
  exit 1
}

HOST_TRIPLE="$(cargo -vV | sed -n 's/^host: //p')"
[ -n "$HOST_TRIPLE" ] || {
  echo "Cargo did not report its Rust host triple" >&2
  exit 1
}

BUILD_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export CARGO_TARGET_DIR="$BUILD_TARGET_DIR"
echo "== building sema (release${FEATURES:+, features enabled}) =="
if [ "$OFFLINE" = 1 ] && [ -n "$FEATURES" ]; then
  cargo build --release --locked --offline -p sema-cli --target "$HOST_TRIPLE" --features "$FEATURES"
elif [ "$OFFLINE" = 1 ]; then
  cargo build --release --locked --offline -p sema-cli --target "$HOST_TRIPLE"
elif [ -n "$FEATURES" ]; then
  cargo build --release --locked -p sema-cli --target "$HOST_TRIPLE" --features "$FEATURES"
else
  cargo build --release --locked -p sema-cli --target "$HOST_TRIPLE"
fi

BUILT="$BUILD_TARGET_DIR/$HOST_TRIPLE/release/sema"
reject_unsafe_path "$BUILT" "built Sema binary"
[ -f "$BUILT" ] || { echo "built Sema binary is missing: $BUILT" >&2; exit 1; }
BINARY_FILE="$(file -b -- "$BUILT")"
case "$HOST_TRIPLE:$BINARY_FILE" in
  aarch64-apple-darwin:Mach-O\ 64-bit\ executable\ arm64*) ;;
  x86_64-apple-darwin:Mach-O\ 64-bit\ executable\ x86_64*) ;;
  aarch64-*:ELF\ 64-bit\ LSB*ARM\ aarch64*) ;;
  x86_64-*:ELF\ 64-bit\ LSB*x86-64*) ;;
  *)
    echo "built Sema architecture does not match Rust host $HOST_TRIPLE: $BINARY_FILE" >&2
    exit 1
    ;;
esac

STAGE="$(mktemp "$PREFIX/.sema-install.XXXXXX")"
trap 'rm -f "$STAGE"' EXIT
install -m 0755 "$BUILT" "$STAGE"
"$STAGE" --version >/dev/null || { echo "built Sema binary failed verification" >&2; exit 1; }
HAD_CURRENT=0
if [ -f "$DEST" ]; then
  stage_recovery "$DEST"
  HAD_CURRENT=1
fi
if ! mv -f "$STAGE" "$DEST"; then
  rm -f "$RECOVERY"
  exit 1
fi
if ! "$DEST" --version >/dev/null; then
  if [ "$HAD_CURRENT" = 1 ]; then
    mv -f "$RECOVERY" "$DEST"
  else
    rm -f "$DEST"
  fi
  echo "installed Sema binary failed final-path verification" >&2
  exit 1
fi
if [ -f "$RECOVERY" ] && ! mv -f "$RECOVERY" "$PREVIOUS"; then
  echo "could not retain the replaced Sema binary; recovery is preserved at $RECOVERY" >&2
  exit 1
fi
trap - EXIT
echo "installed: $DEST"
case ":$PATH:" in
  *":$PREFIX:"*) ;;
  *) echo "note: add $PREFIX to PATH (e.g. echo 'export PATH=\"$PREFIX:\$PATH\"' >> ~/.zshrc)" ;;
esac

echo "done. try:  sema run examples/graphrag"
