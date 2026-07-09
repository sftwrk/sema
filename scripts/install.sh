#!/usr/bin/env bash
# Install Sema on macOS / Linux: build the runtime, place the `sema` binary on
# PATH, and (optionally) fetch the default model bundle. Works anywhere Rust is
# available; the signed prebuilt installers are produced separately (see
# docs/INSTALL.md / cargo-dist).
#
# Usage: scripts/install.sh [--with-models] [--features real-model] [--prefix DIR]
set -euo pipefail
cd "$(dirname "$0")/.."

PREFIX="${PREFIX:-$HOME/.local/bin}"
FEATURES=""
WITH_MODELS=0
while [ $# -gt 0 ]; do
  case "$1" in
    --with-models) WITH_MODELS=1; shift ;;
    --features) FEATURES="--features $2"; shift 2 ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    *) echo "unknown option: $1"; exit 2 ;;
  esac
done

command -v cargo >/dev/null || { echo "Rust/cargo required: https://rustup.rs"; exit 1; }

echo "== building sema (release${FEATURES:+, $FEATURES}) =="
cargo build --release -p sema-cli $FEATURES

mkdir -p "$PREFIX"
install -m 0755 target/release/sema "$PREFIX/sema"
echo "installed: $PREFIX/sema"
case ":$PATH:" in
  *":$PREFIX:"*) ;;
  *) echo "note: add $PREFIX to PATH (e.g. echo 'export PATH=\"$PREFIX:\$PATH\"' >> ~/.zshrc)" ;;
esac

if [ "$WITH_MODELS" = 1 ]; then
  echo "== fetching model bundle =="
  scripts/get-models.sh
fi

echo "done. try:  sema run examples/graphrag"
